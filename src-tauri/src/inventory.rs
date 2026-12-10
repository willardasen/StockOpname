use crate::database::{err, Result, MAX_QTY};
use chrono::{Local, NaiveDate, NaiveDateTime};
use serde::Deserialize;
use sqlx::{Connection, Row, SqliteConnection};

#[derive(Clone, Deserialize, Default)]
pub struct Input {
    pub id: Option<i64>,
    pub product_id: Option<i64>,
    pub name: Option<String>,
    pub brand: Option<String>,
    pub brand_type: Option<String>,
    pub type_number: Option<String>,
    pub color: Option<String>,
    pub size: Option<String>,
    pub stock: Option<i64>,
    pub min_stock: Option<i64>,
    pub qty: Option<i64>,
    pub physical_count: Option<i64>,
    pub expected_stock: Option<i64>,
    pub approved_date_balance: Option<[i64; 2]>,
    pub note: Option<String>,
    pub created_at: Option<String>,
    pub transaction_date: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
}
pub fn quantity(n: i64) -> Result<i64> {
    if (0..=MAX_QTY).contains(&n) {
        Ok(n)
    } else {
        Err("Jumlah stok tidak valid atau stok tidak mencukupi.".into())
    }
}
fn date(input: Option<&str>, old: Option<&str>) -> Result<String> {
    let now = Local::now().naive_local();
    let stamp = match input {
        None => old
            .map(str::to_owned)
            .unwrap_or_else(|| now.format("%Y-%m-%d %H:%M:%S").to_string()),
        Some(day) if day.len() == 10 => {
            NaiveDate::parse_from_str(day, "%Y-%m-%d").map_err(err)?;
            format!(
                "{} {}",
                day,
                old.and_then(|s| s.get(11..19))
                    .map(str::to_owned)
                    .unwrap_or_else(|| now.format("%H:%M:%S").to_string())
            )
        }
        Some(s) => s.to_owned(),
    };
    NaiveDateTime::parse_from_str(&stamp, "%Y-%m-%d %H:%M:%S").map_err(err)?;
    Ok(stamp)
}
const RECONCILE: &str =
    "Riwayat lama tidak konsisten. Rekonsiliasi produk diperlukan sebelum mengoreksi riwayat.";
async fn base(c: &mut SqliteConnection, p: i64) -> Result<i64> {
    let (stored, stock): (Option<i64>, i64) =
        sqlx::query_as("SELECT ledger_base,stock FROM products WHERE id=?")
            .bind(p)
            .fetch_one(&mut *c)
            .await
            .map_err(err)?;
    if let Some(b) = stored {
        return Ok(b);
    }
    let rows=sqlx::query("SELECT type,qty,current_stock_snapshot FROM transactions WHERE product_id=? ORDER BY created_at,id").bind(p).fetch_all(&mut *c).await.map_err(err)?;
    let opening = match rows.first() {
        None => stock,
        Some(r) => {
            let snapshot = r
                .try_get::<Option<i64>, _>(2)
                .map_err(err)?
                .ok_or(RECONCILE)?;
            let qty: i64 = r.try_get(1).map_err(err)?;
            match r.get::<&str, _>(0) {
                "IN" => snapshot.checked_sub(qty),
                "OUT" => snapshot.checked_add(qty),
                _ => None,
            }
            .ok_or(RECONCILE)?
        }
    };
    let mut balance = quantity(opening)?;
    for row in rows {
        let qty: i64 = row.try_get(1).map_err(err)?;
        let snap = row
            .try_get::<Option<i64>, _>(2)
            .map_err(err)?
            .ok_or(RECONCILE)?;
        balance = match row.get::<&str, _>(0) {
            "IN" => quantity(balance.checked_add(qty).ok_or(RECONCILE)?)?,
            "OUT" => quantity(balance.checked_sub(qty).ok_or(RECONCILE)?)?,
            _ => quantity(snap)?,
        };
        if balance != snap {
            return Err(RECONCILE.into());
        }
    }
    if balance != stock {
        return Err(RECONCILE.into());
    }
    sqlx::query("UPDATE products SET ledger_base=? WHERE id=?")
        .bind(opening)
        .bind(p)
        .execute(c)
        .await
        .map_err(err)?;
    Ok(opening)
}
async fn replay(c: &mut SqliteConnection, p: i64, mut balance: i64) -> Result<()> {
    let rows=sqlx::query("SELECT id,type,qty,physical_count,current_stock_snapshot FROM transactions WHERE product_id=? ORDER BY created_at,id").bind(p).fetch_all(&mut *c).await.map_err(err)?;
    for r in rows {
        let id: i64 = r.get(0);
        let qty: i64 = r.try_get(2).map_err(err)?;
        let kind: &str = r.get(1);
        let next = match kind {
            "IN" => quantity(balance.checked_add(qty).ok_or(RECONCILE)?)?,
            "OUT" => quantity(balance.checked_sub(qty).ok_or(RECONCILE)?)?,
            _ => quantity(r.get::<Option<i64>, _>(3).or(r.get(4)).ok_or(RECONCILE)?)?,
        };
        if kind == "ADJUSTMENT" {
            let delta = next - balance;
            sqlx::query("UPDATE transactions SET qty=?,current_stock_snapshot=?,signed_delta=CASE WHEN physical_count IS NOT NULL THEN ? ELSE signed_delta END WHERE id=?")
                .bind(delta.abs()).bind(next).bind(delta).bind(id).execute(&mut *c).await.map_err(err)?;
        } else if r.get::<Option<i64>, _>(4) != Some(next) {
            sqlx::query("UPDATE transactions SET current_stock_snapshot=? WHERE id=?")
                .bind(next)
                .bind(id)
                .execute(&mut *c)
                .await
                .map_err(err)?;
        }
        balance = next;
    }
    set_stock(c, p, balance).await
}
async fn set_stock(c: &mut SqliteConnection, p: i64, n: i64) -> Result<()> {
    sqlx::query("UPDATE products SET stock=? WHERE id=?")
        .bind(n)
        .bind(p)
        .execute(c)
        .await
        .map_err(err)?;
    Ok(())
}
fn opening_note(note: &str) -> &str {
    if note.trim().is_empty() {
        "Stok Awal"
    } else {
        note
    }
}

async fn movement(
    c: &mut SqliteConnection,
    p: i64,
    user: i64,
    input: &Input,
    opening: bool,
    kind: &str,
) -> Result<()> {
    let (stock,brand,unit,ratio):(i64,Option<String>,String,i64)=sqlx::query_as("SELECT p.stock,p.brand,COALESCE(b.calculation_type,'BOX'),COALESCE(b.pcs_per_box,10)
        FROM products p LEFT JOIN brands b ON lower(trim(b.name))=lower(trim(p.brand)) WHERE p.id=? AND p.is_active=1").bind(p).fetch_one(&mut *c).await.map_err(err)?;
    quantity(stock)?;
    if input.expected_stock.is_some_and(|s| s != stock) {
        return Err(
            "Stok berubah selama penghitungan. Muat ulang dan periksa jumlah fisik.".into(),
        );
    }
    let stamp = date(
        input
            .created_at
            .as_deref()
            .or(input.transaction_date.as_deref()),
        None,
    )?;
    let latest: Option<String> =
        sqlx::query_scalar("SELECT MAX(created_at) FROM transactions WHERE product_id=?")
            .bind(p)
            .fetch_one(&mut *c)
            .await
            .map_err(err)?;
    let retro = latest.as_ref().is_some_and(|t| t > &stamp);
    let starting = if retro || latest.is_none() {
        Some(base(c, p).await?)
    } else {
        None
    };
    let (qty, physical, delta) = if kind == "ADJUSTMENT" {
        let n = quantity(input.physical_count.ok_or("Jumlah fisik diperlukan.")?)?;
        ((n - stock).abs(), Some(n), Some(n - stock))
    } else {
        if !matches!(kind, "IN" | "OUT") {
            return Err("Jenis transaksi tidak valid.".into());
        }
        let n =
            quantity(if opening { input.stock } else { input.qty }.ok_or("Jumlah diperlukan.")?)?;
        if n == 0 {
            return Err("Jumlah harus positif.".into());
        }
        (n, None, None)
    };
    let new_stock = if retro {
        stock
    } else {
        quantity(match kind {
            "IN" => stock + qty,
            "OUT" => stock - qty,
            _ => physical.ok_or(RECONCILE)?,
        })?
    };
    let note = if opening {
        Some(opening_note(input.note.as_deref().unwrap_or_default()))
    } else {
        input.note.as_deref()
    };
    sqlx::query("INSERT INTO transactions(product_id,user_id,type,qty,current_stock_snapshot,note,created_at,physical_count,signed_delta,brand_at_entry,calculation_type,pcs_per_box,is_opening)
    VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)").bind(p).bind(user).bind(kind).bind(qty).bind(new_stock).bind(note).bind(stamp).bind(physical).bind(delta).bind(brand).bind(unit).bind(ratio).bind(opening).execute(&mut *c).await.map_err(err)?;
    if retro {
        replay(c, p, starting.ok_or(RECONCILE)?).await
    } else {
        set_stock(c, p, new_stock).await
    }
}
async fn correct(c: &mut SqliteConnection, input: &Input, action: &str) -> Result<i64> {
    let delete = action == "delete_transaction";
    let id = input.id.ok_or("ID transaksi diperlukan.")?;
    let (p, kind, stamp, physical, old_qty, opening): (i64, String, String, Option<i64>, i64, bool) =
        sqlx::query_as(
            "SELECT product_id,type,created_at,physical_count,qty,is_opening FROM transactions WHERE id=?",
        )
        .bind(id)
        .fetch_one(&mut *c)
        .await
        .map_err(err)?;
    if kind == "ADJUSTMENT" && !delete {
        return Err("Adjustment tidak dapat diedit.".into());
    }
    if delete && kind == "ADJUSTMENT" && physical.is_none() {
        sqlx::query("DELETE FROM transactions WHERE id=?")
            .bind(id)
            .execute(&mut *c)
            .await
            .map_err(err)?;
        sqlx::query("UPDATE products SET ledger_base=NULL WHERE id=?")
            .bind(p)
            .execute(c)
            .await
            .map_err(err)?;
        return Ok(p);
    }
    let new_stamp = match input.created_at.as_deref() {
        Some(value) => date(Some(value), Some(&stamp))?,
        None => stamp.clone(),
    };
    let note = input
        .note
        .as_deref()
        .map(|note| if opening { opening_note(note) } else { note });
    let metadata_only = !delete && input.qty.is_none_or(|qty| qty == old_qty);
    if metadata_only {
        let changes_order = new_stamp != stamp
            && sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM transactions WHERE product_id=? AND id<>?
             AND (created_at,id)>(min(?,?),?) AND (created_at,id)<(max(?,?),?))",
            )
            .bind(p)
            .bind(id)
            .bind(&stamp)
            .bind(&new_stamp)
            .bind(id)
            .bind(&stamp)
            .bind(&new_stamp)
            .bind(id)
            .fetch_one(&mut *c)
            .await
            .map_err(err)?;
        if !changes_order {
            sqlx::query("UPDATE transactions SET note=COALESCE(?,note),created_at=? WHERE id=?")
                .bind(note)
                .bind(&new_stamp)
                .bind(id)
                .execute(c)
                .await
                .map_err(err)?;
            return Ok(p);
        }
    }
    let previous_stock: Option<i64> = if metadata_only && action == "update_transaction" {
        Some(
            sqlx::query_scalar("SELECT stock FROM products WHERE id=?")
                .bind(p)
                .fetch_one(&mut *c)
                .await
                .map_err(err)?,
        )
    } else {
        None
    };
    let starting = base(c, p).await?;
    if delete {
        sqlx::query("DELETE FROM transactions WHERE id=?")
            .bind(id)
            .execute(&mut *c)
            .await
            .map_err(err)?;
    } else {
        if let Some(q) = input.qty {
            if quantity(q)? == 0 {
                return Err("Jumlah harus positif.".into());
            }
        }
        sqlx::query("UPDATE transactions SET qty=COALESCE(?,qty),note=COALESCE(?,note),created_at=? WHERE id=?").bind(input.qty).bind(note).bind(new_stamp).bind(id).execute(&mut *c).await.map_err(err)?;
    }
    replay(c, p, starting).await?;
    if let Some(before) = previous_stock {
        let after: i64 = sqlx::query_scalar("SELECT stock FROM products WHERE id=?")
            .bind(p)
            .fetch_one(&mut *c)
            .await
            .map_err(err)?;
        if before != after && input.approved_date_balance != Some([before, after]) {
            return Err(format!("DATE_BALANCE:{before}:{after}"));
        }
    }
    Ok(p)
}
async fn product(c: &mut SqliteConnection, user: i64, input: &Input, create: bool) -> Result<i64> {
    let id = input.id.unwrap_or(-1);
    if let Some(name) = &input.name {
        if name.trim().is_empty() {
            return Err("Nama produk diperlukan.".into());
        }
        let duplicate:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM products WHERE is_active=1 AND lower(trim(name))=lower(trim(?)) AND id<>?)").bind(name).bind(if create{-1}else{id}).fetch_one(&mut *c).await.map_err(err)?;
        if duplicate {
            return Err("Varian produk sudah terdaftar.".into());
        }
    }
    if let Some(n) = input.min_stock {
        quantity(n)?;
    }
    if create {
        quantity(input.stock.unwrap_or(0))?;
        let id=sqlx::query("INSERT INTO products(name,brand,brand_type,type_number,color,size,stock,min_stock,created_at,ledger_base) VALUES(?,?,?,?,?,?,0,?,?,0)")
            .bind(input.name.as_deref().ok_or("Nama produk diperlukan.")?.trim()).bind(&input.brand).bind(&input.brand_type).bind(&input.type_number).bind(&input.color).bind(&input.size).bind(input.min_stock.unwrap_or(5)).bind(date(input.transaction_date.as_deref(),None)?).execute(&mut *c).await.map_err(err)?.last_insert_rowid();
        if input.stock.unwrap_or(0) > 0 {
            movement(c, id, user, input, true, "IN").await?
        }
        return Ok(id);
    }
    if input.stock.is_some() {
        return Err("Ubah stok melalui transaksi.".into());
    }
    let result=sqlx::query("UPDATE products SET name=COALESCE(?,name),brand=COALESCE(?,brand),brand_type=COALESCE(?,brand_type),type_number=COALESCE(?,type_number),color=COALESCE(?,color),size=COALESCE(?,size),min_stock=COALESCE(?,min_stock) WHERE id=? AND is_active=1")
        .bind(&input.name).bind(&input.brand).bind(&input.brand_type).bind(&input.type_number).bind(&input.color).bind(&input.size).bind(input.min_stock).bind(id).execute(&mut *c).await.map_err(err)?;
    if result.rows_affected() != 1 {
        return Err("Produk tidak ditemukan.".into());
    }
    if input.transaction_date.is_some() || input.note.is_some() {
        let opening: Option<(i64, String)> = sqlx::query_as(
            "SELECT id,created_at FROM transactions WHERE product_id=? AND is_opening=1",
        )
        .bind(id)
        .fetch_optional(&mut *c)
        .await
        .map_err(err)?;
        if let Some((tx, old)) = opening {
            let stamp = date(input.transaction_date.as_deref(), Some(&old))?;
            if old != stamp || input.note.is_some() {
                correct(
                    c,
                    &Input {
                        id: Some(tx),
                        created_at: Some(stamp.clone()),
                        note: input.note.clone(),
                        ..Default::default()
                    },
                    "update_product",
                )
                .await?;
            }
            sqlx::query("UPDATE products SET created_at=? WHERE id=?")
                .bind(stamp)
                .bind(id)
                .execute(&mut *c)
                .await
                .map_err(err)?;
        }
    }
    Ok(id)
}

pub async fn write(
    c: &mut SqliteConnection,
    user: i64,
    action: &str,
    input: &Input,
) -> Result<i64> {
    let mut tx = c.begin_with("BEGIN IMMEDIATE").await.map_err(err)?;
    let p = match action {
        "create_product" | "update_product" => {
            product(&mut tx, user, input, action == "create_product").await?
        }
        "delete_product" => {
            let id = input.id.ok_or("ID produk diperlukan.")?;
            sqlx::query("UPDATE products SET is_active=0 WHERE id=? AND is_active=1")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(err)?;
            id
        }
        "create_transaction" | "adjust_stock" => {
            let p = input.product_id.ok_or("ID produk diperlukan.")?;
            let kind = if action == "adjust_stock" {
                "ADJUSTMENT"
            } else {
                input
                    .kind
                    .as_deref()
                    .filter(|s| matches!(*s, "IN" | "OUT"))
                    .ok_or("Jenis transaksi tidak valid.")?
            };
            movement(&mut tx, p, user, input, false, kind).await?;
            p
        }
        "update_transaction" | "delete_transaction" => correct(&mut tx, input, action).await?,
        _ => return Err("Operasi tidak dikenal.".into()),
    };
    tx.commit().await.map_err(err)?;
    Ok(p)
}

#[derive(Deserialize)]
pub struct SizeLine {
    size: String,
    qty: i64,
}

#[tauri::command]
pub async fn size_batch(
    db: tauri::State<'_, crate::database::Database>,
    action: String,
    input: Input,
    lines: Vec<SizeLine>,
) -> Result<()> {
    let (_guard, user) = db.authenticated().await?;
    let mut c = db.pool.acquire().await.map_err(err)?;
    batch(&mut c, user, &action, &input, &lines).await
}

pub async fn batch(
    c: &mut SqliteConnection,
    user: i64,
    action: &str,
    input: &Input,
    lines: &[SizeLine],
) -> Result<()> {
    let mut tx = c.begin_with("BEGIN IMMEDIATE").await.map_err(err)?;
    size_movements(&mut tx, user, action, input, lines).await?;
    tx.commit().await.map_err(err)
}

async fn size_movements(
    c: &mut SqliteConnection,
    user: i64,
    action: &str,
    input: &Input,
    lines: &[SizeLine],
) -> Result<()> {
    if lines.is_empty() || !matches!(action, "create" | "IN" | "OUT") {
        return Err("Pilih ukuran dan jumlah.".into());
    }
    let unit: String = sqlx::query_scalar("SELECT calculation_type FROM brands WHERE name=?")
        .bind(&input.brand)
        .fetch_one(&mut *c)
        .await
        .map_err(err)?;
    if unit != "SIZE" {
        return Err("Merek harus menggunakan satuan Pasang.".into());
    }
    let parts = [
        &input.brand,
        &input.brand_type,
        &input.type_number,
        &input.color,
    ];
    let name = parts
        .iter()
        .filter_map(|s| s.as_deref())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if input.color.as_deref().unwrap_or("").trim().is_empty()
        || [&input.brand_type, &input.type_number]
            .iter()
            .all(|s| s.as_deref().unwrap_or("").trim().is_empty())
    {
        return Err("Isi warna dan tipe atau nomor tipe produk.".into());
    }
    let mut seen = std::collections::HashSet::new();
    for line in lines {
        let size = line.size.trim();
        if size.is_empty() || !seen.insert(size) {
            return Err("Ukuran kosong atau berulang.".into());
        }
        let qty = quantity(line.qty)?;
        let variant = format!("{name} Size {size}");
        let ids:Vec<i64>=sqlx::query_scalar("SELECT id FROM products WHERE is_active=1 AND brand=? AND coalesce(brand_type,'')=coalesce(?,'') AND coalesce(type_number,'')=coalesce(?,'') AND color=? AND size=?")
            .bind(&input.brand).bind(&input.brand_type).bind(&input.type_number).bind(&input.color).bind(size).fetch_all(&mut *c).await.map_err(err)?;
        let mut data = input.clone();
        data.name = Some(variant);
        data.size = Some(size.to_owned());
        data.qty = Some(qty);
        if ids.len() > 1 {
            return Err(format!(
                "Ukuran {size} memiliki lebih dari satu produk aktif."
            ));
        }
        if action == "create" {
            if !ids.is_empty() {
                return Err(format!("Ukuran {size} sudah terdaftar."));
            }
            data.stock = Some(qty);
            product(c, user, &data, true).await?;
        } else {
            if qty == 0 {
                return Err(format!("Ukuran {size}: jumlah harus positif."));
            }
            let id = match ids.first() {
                Some(&id) => id,
                None if action == "IN" => {
                    data.stock = Some(0);
                    data.transaction_date = data.created_at.clone();
                    product(c, user, &data, true).await?
                }
                None => return Err(format!("Ukuran {size} belum memiliki stok.")),
            };
            movement(c, id, user, &data, false, action)
                .await
                .map_err(|e| format!("Ukuran {size}: {e}"))?;
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum StockAmount {
    Units { qty: i64 },
    Sizes { sizes: Vec<SizeLine> },
}

#[derive(Deserialize)]
pub struct StockLine {
    product_id: i64,
    #[serde(flatten)]
    amount: StockAmount,
}

#[tauri::command]
pub async fn stock_batch(
    db: tauri::State<'_, crate::database::Database>,
    kind: String,
    day: String,
    note: String,
    lines: Vec<StockLine>,
) -> Result<()> {
    let (_guard, user) = db.authenticated().await?;
    let mut c = db.pool.acquire().await.map_err(err)?;
    save_stock_batch(&mut c, user, &kind, &day, &note, &lines).await
}

pub async fn save_stock_batch(
    c: &mut SqliteConnection,
    user: i64,
    kind: &str,
    day: &str,
    note: &str,
    lines: &[StockLine],
) -> Result<()> {
    if !matches!(kind, "IN" | "OUT") || lines.is_empty() || note.trim().is_empty() {
        return Err("Isi jenis transaksi, produk dan catatan.".into());
    }
    let stamp = date(Some(day), None)?;
    let mut tx = c.begin_with("BEGIN IMMEDIATE").await.map_err(err)?;
    for line in lines {
        let row = sqlx::query("SELECT name,brand,brand_type,type_number,color FROM products WHERE id=? AND is_active=1")
            .bind(line.product_id).fetch_optional(&mut *tx).await.map_err(err)?
            .ok_or("Produk sudah tidak aktif.")?;
        let mut input = Input {
            created_at: Some(stamp.clone()),
            note: Some(note.trim().to_owned()),
            ..Default::default()
        };
        let result = match &line.amount {
            StockAmount::Units { qty } => {
                input.qty = Some(*qty);
                movement(&mut tx, line.product_id, user, &input, false, kind).await
            }
            StockAmount::Sizes { sizes } => {
                input.brand = row.get("brand");
                input.brand_type = row.get("brand_type");
                input.type_number = row.get("type_number");
                input.color = row.get("color");
                size_movements(&mut tx, user, kind, &input, sizes).await
            }
        };
        result.map_err(|e| format!("{}: {e}", row.get::<String, _>("name")))?;
    }
    tx.commit().await.map_err(err)
}

#[derive(Deserialize)]
pub struct ProductEntry {
    input: Input,
    sizes: Option<Vec<SizeLine>>,
}

#[tauri::command]
pub async fn check_product_entry(
    db: tauri::State<'_, crate::database::Database>,
    entry: ProductEntry,
) -> Result<()> {
    let (_guard, _) = db.authenticated().await?;
    let input = &entry.input;
    let name = input.name.as_deref().ok_or("Nama produk diperlukan.")?;
    let sizes: Vec<_> = entry
        .sizes
        .iter()
        .flatten()
        .map(|line| line.size.trim())
        .collect();
    let duplicate: Option<String> = sqlx::query_scalar(
        "WITH candidates AS (
            SELECT ?1 AS name, NULL AS size WHERE ?2=0
            UNION ALL SELECT ?1 || ' Size ' || value, value FROM json_each(?3)
        )
        SELECT c.name FROM candidates c JOIN products p ON p.is_active=1 AND
          (lower(trim(p.name))=lower(trim(c.name)) OR
           (c.size IS NOT NULL AND p.brand=?4 AND coalesce(p.brand_type,'')=coalesce(?5,'')
            AND coalesce(p.type_number,'')=coalesce(?6,'') AND p.color=?7 AND p.size=c.size))
        LIMIT 1",
    )
    .bind(name)
    .bind(entry.sizes.is_some())
    .bind(serde_json::to_string(&sizes).map_err(err)?)
    .bind(&input.brand)
    .bind(&input.brand_type)
    .bind(&input.type_number)
    .bind(&input.color)
    .fetch_optional(&db.pool)
    .await
    .map_err(err)?;
    if let Some(name) = duplicate {
        return Err(format!("{name} sudah terdaftar di Daftar Produk."));
    }
    Ok(())
}

#[tauri::command]
pub async fn product_batch(
    db: tauri::State<'_, crate::database::Database>,
    entries: Vec<ProductEntry>,
    day: String,
    note: String,
) -> Result<()> {
    let (_guard, user) = db.authenticated().await?;
    let mut c = db.pool.acquire().await.map_err(err)?;
    create_products(&mut c, user, entries, &day, &note).await
}

pub async fn create_products(
    c: &mut SqliteConnection,
    user: i64,
    entries: Vec<ProductEntry>,
    day: &str,
    note: &str,
) -> Result<()> {
    if entries.is_empty() {
        return Err("Tambahkan minimal satu produk.".into());
    }
    let stamp = date(Some(day), None)?;
    let mut tx = c.begin_with("BEGIN IMMEDIATE").await.map_err(err)?;
    for (index, entry) in entries.into_iter().enumerate() {
        let mut input = entry.input;
        input.created_at = Some(stamp.clone());
        input.transaction_date = Some(stamp.clone());
        input.note = Some(note.trim().into());
        let result = match entry.sizes {
            Some(sizes) => size_movements(&mut tx, user, "create", &input, &sizes).await,
            None => product(&mut tx, user, &input, true).await.map(|_| ()),
        };
        result.map_err(|error| {
            format!(
                "Produk {} ({}): {error}",
                index + 1,
                input.name.as_deref().unwrap_or("")
            )
        })?;
    }
    tx.commit().await.map_err(err)
}
