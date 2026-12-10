use crate::{
    auth, commands,
    database::{options, Database, Result},
    inventory::{write, Input},
    queries::{self, Count},
};
use sqlx::Connection;
use std::path::Path;

async fn fixture(dir: &Path) -> Database {
    let db = Database::open(dir, "stock.db").await.unwrap();
    let hash = bcrypt::hash("fixture only", 4).unwrap();
    sqlx::query("INSERT INTO users(username,password) VALUES('test',?)")
        .bind(hash)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO brands(name) VALUES('A'),('B')")
        .execute(&db.pool)
        .await
        .unwrap();
    db
}
async fn product(db: &Database, name: &str, brand: &str, qty: i64) -> i64 {
    let mut c = db.pool.acquire().await.unwrap();
    write(
        &mut c,
        1,
        "create_product",
        &Input {
            name: Some(name.into()),
            brand: Some(brand.into()),
            min_stock: Some(0),
            stock: Some(qty),
            transaction_date: Some("2026-01-01 12:00:00".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap()
}
async fn move_stock(db: &Database, p: i64, kind: &str, qty: i64, day: &str) -> Result<i64> {
    let mut c = db.pool.acquire().await.unwrap();
    write(
        &mut c,
        1,
        "create_transaction",
        &Input {
            product_id: Some(p),
            kind: Some(kind.into()),
            qty: Some(qty),
            created_at: Some(day.into()),
            ..Default::default()
        },
    )
    .await
}
async fn adjust(db: &Database, p: i64, n: i64, day: &str) -> i64 {
    let mut c = db.pool.acquire().await.unwrap();
    write(
        &mut c,
        1,
        "adjust_stock",
        &Input {
            product_id: Some(p),
            physical_count: Some(n),
            created_at: Some(day.into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    sqlx::query_scalar("SELECT MAX(id) FROM transactions")
        .fetch_one(&mut *c)
        .await
        .unwrap()
}
async fn state(db: &Database, p: i64) -> (i64, i64) {
    sqlx::query_as("SELECT stock,(SELECT count(*) FROM transactions WHERE product_id=p.id) FROM products p WHERE id=?").bind(p).fetch_one(&db.pool).await.unwrap()
}
async fn correct(db: &Database, id: i64, qty: Option<i64>) -> Result<i64> {
    let mut c = db.pool.acquire().await.unwrap();
    write(
        &mut c,
        1,
        if qty.is_some() {
            "update_transaction"
        } else {
            "delete_transaction"
        },
        &Input {
            id: Some(id),
            qty,
            ..Default::default()
        },
    )
    .await
}
#[test]
fn edit_movement_metadata_preserves_stock_and_requires_review_across_counts() {
    tauri::async_runtime::block_on(async {
        for (kind, balance, after_count) in [("OUT", 6, 4), ("IN", 14, 12)] {
            let tmp = tempfile::tempdir().unwrap();
            let db = fixture(tmp.path()).await;
            let p = product(&db, "sample", "A", 10).await;
            move_stock(&db, p, kind, 4, "2026-01-02 09:30:00")
                .await
                .unwrap();
            let id = sqlx::query_scalar(
                "SELECT id FROM transactions WHERE product_id=? AND is_opening=0",
            )
            .bind(p)
            .fetch_one(&db.pool)
            .await
            .unwrap();
            let mut conn = db.pool.acquire().await.unwrap();
            let mut edit = Input {
                id: Some(id),
                note: Some("catatan baru".into()),
                ..Default::default()
            };
            // A note or order-preserving date change must never write a balance.
            sqlx::query("CREATE TRIGGER no_stock_update BEFORE UPDATE OF stock ON products BEGIN SELECT RAISE(ABORT,'stock touched'); END")
                .execute(&mut *conn).await.unwrap();
            write(&mut conn, 1, "update_transaction", &edit)
                .await
                .unwrap();
            edit.created_at = Some("2026-01-03".into());
            edit.qty = Some(4); // Also support callers that resend the original quantity.
            write(&mut conn, 1, "update_transaction", &edit)
                .await
                .unwrap();
            write(&mut conn, 1, "update_transaction", &edit)
                .await
                .unwrap();
            assert_eq!(state(&db, p).await, (balance, 2));
            sqlx::query("DROP TRIGGER no_stock_update")
                .execute(&mut *conn)
                .await
                .unwrap();
            adjust(&db, p, 8, "2026-01-04").await;
            edit.created_at = Some("2026-01-05".into());
            let error = write(&mut conn, 1, "update_transaction", &edit)
                .await
                .unwrap_err();
            assert_eq!(error, format!("DATE_BALANCE:8:{after_count}"));
            assert_eq!(state(&db, p).await, (8, 3));
            let row: (String, String, i64, i64) = sqlx::query_as(
                "SELECT created_at,note,qty,current_stock_snapshot FROM transactions WHERE id=?",
            )
            .bind(id)
            .fetch_one(&mut *conn)
            .await
            .unwrap();
            assert_eq!(
                row,
                (
                    "2026-01-03 09:30:00".into(),
                    "catatan baru".into(),
                    4,
                    balance
                )
            );
            edit.approved_date_balance = Some([8, after_count]);
            write(&mut conn, 1, "update_transaction", &edit)
                .await
                .unwrap();
            drop(conn);
            db.pool.close().await;
            drop(db);
            let reopened = Database::open(tmp.path(), "stock.db").await.unwrap();
            assert_eq!(state(&reopened, p).await, (after_count, 3));
        }
    });
}
#[test]
fn quantity_edit_replaces_original_movement_once() {
    tauri::async_runtime::block_on(async {
        let tmp = tempfile::tempdir().unwrap();
        let db = fixture(tmp.path()).await;
        let p = product(&db, "sample", "A", 10).await;
        move_stock(&db, p, "IN", 7, "2026-01-02").await.unwrap();
        move_stock(&db, p, "OUT", 4, "2026-01-03").await.unwrap();
        for (id, qty, incoming, outgoing) in [
            (2, 9, 9, 4),
            (2, 5, 5, 4),
            (3, 6, 5, 6),
            (3, 2, 5, 2),
            (3, 2, 5, 2),
        ] {
            correct(&db, id, Some(qty)).await.unwrap();
            assert_eq!(state(&db, p).await, (10 + incoming - outgoing, 3));
            let history: Vec<(i64, i64)> = sqlx::query_as(
                "SELECT qty,current_stock_snapshot FROM transactions ORDER BY created_at,id",
            )
            .fetch_all(&db.pool)
            .await
            .unwrap();
            assert_eq!(
                history,
                vec![
                    (10, 10),
                    (incoming, 10 + incoming),
                    (outgoing, 10 + incoming - outgoing)
                ]
            );
        }
        assert!(correct(&db, 3, Some(16)).await.is_err());
        assert_eq!(state(&db, p).await, (13, 3));
        assert_eq!(
            sqlx::query_as::<_, (i64, i64)>(
                "SELECT qty,current_stock_snapshot FROM transactions WHERE id=3"
            )
            .fetch_one(&db.pool)
            .await
            .unwrap(),
            (2, 13)
        );
    })
}
#[test]
fn remembered_login_survives_restart_until_expiry_or_logout() {
    tauri::async_runtime::block_on(async {
        let tmp = tempfile::tempdir().unwrap();
        let db = fixture(tmp.path()).await;
        let before = chrono::Utc::now().timestamp();
        auth::authenticate(&db, "test".into(), "fixture only".into(), None)
            .await
            .unwrap();
        let expiry = db.session.read().await.expires_at;
        assert!((before + 259200..=chrono::Utc::now().timestamp() + 259200).contains(&expiry));
        db.pool.close().await;
        drop(db);
        let db = Database::open(tmp.path(), "stock.db").await.unwrap();
        assert_eq!(db.authenticated().await.unwrap().1, 1);
        assert_eq!(db.session.read().await.expires_at, expiry);
        db.session.write().await.expires_at = chrono::Utc::now().timestamp();
        assert!(db.authenticated().await.is_err());
        sqlx::query("UPDATE remembered_session SET expires_at=0")
            .execute(&db.pool)
            .await
            .unwrap();
        db.pool.close().await;
        drop(db);
        let db = Database::open(tmp.path(), "stock.db").await.unwrap();
        assert!(db.authenticated().await.is_err());
        auth::authenticate(&db, "test".into(), "fixture only".into(), None)
            .await
            .unwrap();
        let token = std::fs::read(db.path.with_extension("session")).unwrap();
        auth::forget(&db).await.unwrap();
        std::fs::write(db.path.with_extension("session"), token).unwrap();
        db.pool.close().await;
        drop(db);
        let db = Database::open(tmp.path(), "stock.db").await.unwrap();
        assert!(db.authenticated().await.is_err());
    })
}
#[test]
fn concurrent_out_and_atomic_failure() {
    tauri::async_runtime::block_on(async {
        let temp = tempfile::tempdir().unwrap();
        let db = fixture(temp.path()).await;
        let p = product(&db, "sample", "A", 10).await;
        let a = move_stock(&db, p, "OUT", 7, "2026-01-02");
        let b = move_stock(&db, p, "OUT", 7, "2026-01-02");
        let (a, b) = tokio::join!(a, b);
        assert_ne!(a.is_ok(), b.is_ok());
        assert_eq!(state(&db, p).await, (3, 2));
        for invalid in [-1, 0, i64::MAX] {
            assert!(move_stock(&db, p, "IN", invalid, "2026-01-03")
                .await
                .is_err());
        }
        assert!(serde_json::from_str::<Input>(r#"{"qty":1.5}"#).is_err());
        sqlx::query("CREATE TRIGGER fail_history BEFORE INSERT ON transactions BEGIN SELECT RAISE(ABORT,'fixture failure'); END").execute(&db.pool).await.unwrap();
        assert!(move_stock(&db, p, "IN", 2, "2026-01-03").await.is_err());
        assert_eq!(state(&db, p).await, (3, 2));
        let mut c = db.pool.acquire().await.unwrap();
        assert!(write(
            &mut c,
            1,
            "create_product",
            &Input {
                name: Some("partial".into()),
                stock: Some(3),
                ..Default::default()
            }
        )
        .await
        .is_err());
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM products")
                .fetch_one(&mut *c)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT min_stock FROM products")
                .fetch_one(&mut *c)
                .await
                .unwrap(),
            0
        );
    })
}
#[test]
fn count_anchors_historical_corrections_and_signed_reversals() {
    tauri::async_runtime::block_on(async {
        let tmp = tempfile::tempdir().unwrap();
        let db = fixture(tmp.path()).await;
        let p = product(&db, "sample", "A", 10).await;
        let count = adjust(&db, p, 8, "2026-01-03").await;
        correct(&db, 1, Some(12)).await.unwrap();
        assert_eq!(state(&db, p).await, (8, 2));
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT signed_delta FROM transactions WHERE id=?")
                .bind(count)
                .fetch_one(&db.pool)
                .await
                .unwrap(),
            -4
        );
        move_stock(&db, p, "IN", 3, "2026-01-02").await.unwrap();
        assert_eq!(state(&db, p).await, (8, 3));
        correct(&db, count, None).await.unwrap();
        assert_eq!(state(&db, p).await, (15, 2));
        let plus = adjust(&db, p, 23, "2026-01-04").await;
        correct(&db, plus, None).await.unwrap();
        assert_eq!(state(&db, p).await, (15, 2));
        correct(&db, 1, None).await.unwrap();
        assert_eq!(state(&db, p).await, (3, 1));
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT current_stock_snapshot FROM transactions")
                .fetch_one(&db.pool)
                .await
                .unwrap(),
            3
        );
    })
}
#[test]
fn brand_day_and_midnight() {
    tauri::async_runtime::block_on(async {
        let tmp = tempfile::tempdir().unwrap();
        let db = fixture(tmp.path()).await;
        let p = product(&db, "one", "A", 0).await;
        let other = product(&db, "two", "B", 0).await;
        move_stock(&db, p, "IN", 4, "2026-01-01 23:59:59")
            .await
            .unwrap();
        move_stock(&db, p, "IN", 3, "2026-01-02 00:00:00")
            .await
            .unwrap();
        move_stock(&db, other, "IN", 5, "2026-01-02 01:30:00")
            .await
            .unwrap();
        for (brand, system, n) in [("A", 7, 7), ("B", 5, 4), ("A", 7, 6)] {
            queries::save_count(
                &db.pool,
                1,
                Count {
                    brand: brand.into(),
                    system_stock: system,
                    physical_stock: n,
                    note: None,
                },
                "2026-01-02",
            )
            .await
            .unwrap();
        }
        let rows: Vec<(i64, String, i64, i64)> =
            sqlx::query_as("SELECT id,brand,total_in,difference FROM global_opname ORDER BY id")
                .fetch_all(&db.pool)
                .await
                .unwrap();
        assert_eq!(rows, vec![(1, "A".into(), 3, -1), (2, "B".into(), 5, -1)]);
        assert_eq!(state(&db, p).await, (7, 2));
    })
}
#[test]
fn wal_restore_failure_session_and_restart() {
    tauri::async_runtime::block_on(async {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        let db = fixture(&dir).await;
        assert!(db.authenticated().await.is_err());
        assert!(
            auth::authenticate(&db, "test".into(), "invalid".into(), None)
                .await
                .is_err()
        );
        auth::authenticate(&db, "test".into(), "fixture only".into(), None)
            .await
            .unwrap();
        let p = product(&db, "fixture", "A", 5).await;
        let (_work, _actor) = db.authenticated().await.unwrap();
        assert!(db.session.try_write().is_err());
        drop(_work);
        assert!(Database::open(&dir, "stock.db").await.is_err());
        let backup = tmp.path().join("saved.db");
        assert!(db.path.with_extension("db-wal").metadata().unwrap().len() > 32);
        commands::export_db(&db, &backup).await.unwrap();
        move_stock(&db, p, "IN", 4, "2026-01-02").await.unwrap();
        assert!(commands::export_db(&db, &db.path).await.is_err());
        let invalid = tmp.path().join("wrong.db");
        std::fs::write(&invalid, b"ordinary text").unwrap();
        let mut session = db.session.write().await;
        assert!(commands::restore_session(&db, &mut session, &invalid)
            .await
            .is_err());
        assert_eq!(session.user, Some(1));
        sqlx::query("CREATE TRIGGER fail_restore BEFORE INSERT ON products BEGIN SELECT RAISE(ABORT,'fixture failure'); END").execute(&db.pool).await.unwrap();
        assert!(commands::restore_session(&db, &mut session, &backup)
            .await
            .is_err());
        assert_eq!(state(&db, p).await, (9, 2));
        assert_eq!(session.user, Some(1));
        sqlx::query("DROP TRIGGER fail_restore")
            .execute(&db.pool)
            .await
            .unwrap();
        let recovery = commands::restore_session(&db, &mut session, &backup)
            .await
            .unwrap();
        assert!(session.user.is_none());
        drop(session);
        assert_eq!(state(&db, p).await, (5, 1));
        let mut old = sqlx::SqliteConnection::connect_with(&options(&recovery).read_only(true))
            .await
            .unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT stock FROM products")
                .fetch_one(&mut old)
                .await
                .unwrap(),
            9
        );
        db.pool.close().await;
        drop(db);
        let again = Database::open(&dir, "stock.db").await.unwrap();
        assert_eq!(state(&again, p).await, (5, 1));
        assert!(again.authenticated().await.is_err());
    })
}
#[test]
fn backdated_count_persists_the_observed_snapshot() {
    tauri::async_runtime::block_on(async {
        let tmp = tempfile::tempdir().unwrap();
        let db = fixture(tmp.path()).await;
        let p = product(&db, "backdated", "A", 3).await;
        move_stock(&db, p, "IN", 4, "2026-01-03").await.unwrap();
        let count = adjust(&db, p, 2, "2026-01-02").await;
        assert_eq!(state(&db, p).await, (6, 3));
        db.pool.close().await;
        drop(db);
        let db = Database::open(tmp.path(), "stock.db").await.unwrap();
        let row: (i64,i64,i64,i64) = sqlx::query_as(
            "SELECT physical_count,current_stock_snapshot,signed_delta,qty FROM transactions WHERE id=?"
        ).bind(count).fetch_one(&db.pool).await.unwrap();
        assert_eq!(row, (2, 2, -1, 1));
        let latest: i64 = sqlx::query_scalar("SELECT current_stock_snapshot FROM transactions ORDER BY created_at DESC,id DESC LIMIT 1")
            .fetch_one(&db.pool).await.unwrap();
        assert_eq!(latest, 6);
        assert_eq!(state(&db, p).await, (6, 3));
    })
}
#[test]
fn invalid_inventory_backup_preserves_live_data_and_session() {
    tauri::async_runtime::block_on(async {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        let db = fixture(&dir).await;
        let p = product(&db, "valid", "A", 4).await;
        auth::authenticate(&db, "test".into(), "fixture only".into(), None)
            .await
            .unwrap();
        for (i, change) in [
            "UPDATE products SET stock=-1",
            "UPDATE products SET min_stock=1.5",
            "UPDATE products SET stock=NULL",
            "UPDATE products SET ledger_base=9007199254740992",
            "UPDATE brands SET calculation_type='OTHER'",
            "UPDATE brands SET pcs_per_box=0",
            "UPDATE transactions SET qty=0",
            "UPDATE transactions SET physical_count=2",
            "UPDATE transactions SET current_stock_snapshot='invalid'",
            "INSERT INTO global_opname(date,system_stock,physical_stock,difference) VALUES('2026-01-02',3,1,2)",
        ].iter().enumerate() {
            let backup = tmp.path().join(format!("invalid-{i}.db"));
            commands::export_db(&db,&backup).await.unwrap();
            let mut copy = sqlx::SqliteConnection::connect_with(&options(&backup)).await.unwrap();
            sqlx::QueryBuilder::<sqlx::Sqlite>::new(*change).build().execute(&mut copy).await.unwrap();
            assert_eq!(sqlx::query_scalar::<_,String>("PRAGMA integrity_check").fetch_one(&mut copy).await.unwrap(),"ok");
            copy.close().await.unwrap();
            let mut session = db.session.write().await;
            let error = commands::restore_session(&db,&mut session,&backup).await.unwrap_err();
            assert!(error.contains("Nilai persediaan"), "{error}");
            assert_eq!(session.user,Some(1));
            assert_eq!(state(&db,p).await,(4,1));
        }
        assert!(!std::fs::read_dir(&dir).unwrap().any(|entry| entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("sebelum-restore-")));
        move_stock(&db, p, "IN", 1, "2026-01-03").await.unwrap();
        assert_eq!(state(&db, p).await, (5, 2));
    })
}
#[test]
fn opening_notes_default_and_repair_blank_history() {
    tauri::async_runtime::block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let db = fixture(dir.path()).await;
        let mut c = db.pool.acquire().await.unwrap();
        for (name, note, expected) in [
            ("blank", "", "Stok Awal"),
            ("space", " \t ", "Stok Awal"),
            ("custom", "Stok gudang", "Stok gudang"),
        ] {
            let id = write(
                &mut c,
                1,
                "create_product",
                &Input {
                    name: Some(name.into()),
                    brand: Some("A".into()),
                    stock: Some(10),
                    note: Some(note.into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            let stored: String =
                sqlx::query_scalar("SELECT note FROM transactions WHERE product_id=?")
                    .bind(id)
                    .fetch_one(&mut *c)
                    .await
                    .unwrap();
            assert_eq!(stored, expected);
        }
        write(
            &mut c,
            1,
            "update_product",
            &Input {
                id: Some(1),
                note: Some(" ".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT note FROM transactions WHERE product_id=1")
                .fetch_one(&mut *c)
                .await
                .unwrap(),
            "Stok Awal"
        );
        move_stock(&db, 1, "IN", 2, "2099-01-01").await.unwrap();
        crate::database::statements(
            &mut c,
            "UPDATE transactions SET note='' WHERE id=1; PRAGMA user_version=1;",
        )
        .await
        .unwrap();
        drop(c);
        db.pool.close().await;
        drop(db);

        let reopened = Database::open(dir.path(), "stock.db").await.unwrap();
        let history: Vec<(Option<String>, i64, i64)> =
            sqlx::query_as("SELECT note,qty,current_stock_snapshot FROM transactions ORDER BY id")
                .fetch_all(&reopened.pool)
                .await
                .unwrap();
        assert_eq!(
            history,
            [
                (Some("Stok Awal".into()), 10, 10),
                (Some("Stok Awal".into()), 10, 10),
                (Some("Stok gudang".into()), 10, 10),
                (None, 2, 12),
            ]
        );
        assert_eq!(state(&reopened, 1).await, (12, 2));
    })
}

#[test]
fn legacy_migration_preserves_ids_and_unknown_history() {
    tauri::async_runtime::block_on(async {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("stock.db");
        let mut c = sqlx::SqliteConnection::connect_with(&options(&path).create_if_missing(true))
            .await
            .unwrap();
        let old =
            include_str!("schema.sql").replace("date TEXT NOT NULL,", "date TEXT NOT NULL UNIQUE,");
        for s in old.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            sqlx::QueryBuilder::<sqlx::Sqlite>::new(s)
                .build()
                .execute(&mut c)
                .await
                .unwrap();
        }
        sqlx::query("ALTER TABLE products DROP COLUMN size")
            .execute(&mut c)
            .await
            .unwrap();
        sqlx::query("INSERT INTO global_opname(id,date,system_stock,physical_stock,difference) VALUES(31,'2025-01-01',5,5,0)").execute(&mut c).await.unwrap();
        sqlx::query("INSERT INTO products(id,name,stock) VALUES(9,'old',7)")
            .execute(&mut c)
            .await
            .unwrap();
        crate::database::migrate(&mut c).await.unwrap();
        crate::database::migrate(&mut c).await.unwrap();
        assert_eq!(
            sqlx::query_as::<_, (i64, Option<String>)>("SELECT id,brand FROM global_opname")
                .fetch_one(&mut c)
                .await
                .unwrap(),
            (31, None)
        );
        assert_eq!(
            sqlx::query_as::<_, (i64, i64)>(
                "SELECT stock,(SELECT count(*) FROM transactions) FROM products"
            )
            .fetch_one(&mut c)
            .await
            .unwrap(),
            (7, 0)
        );
    })
}

#[test]
fn size_models_preserve_variants_and_batch_atomicity() {
    tauri::async_runtime::block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let db = fixture(dir.path()).await;
        sqlx::query("UPDATE brands SET calculation_type='SIZE',pcs_per_box=1 WHERE name='A'")
            .execute(&db.pool)
            .await
            .unwrap();
        let mut c = db.pool.acquire().await.unwrap();
        let mut input = Input {
            brand: Some("A".into()),
            brand_type: Some("MF".into()),
            type_number: Some("202".into()),
            color: Some("Kopi".into()),
            ..Default::default()
        };
        let lines = |pairs: &[(&str, i64)]| {
            pairs
                .iter()
                .map(|(size, qty)| {
                    serde_json::from_value(serde_json::json!({"size":size,"qty":qty})).unwrap()
                })
                .collect::<Vec<_>>()
        };
        let batch = crate::inventory::batch;
        batch(
            &mut c,
            1,
            "create",
            &input,
            &lines(&[("40", 2), ("41", 2), ("42", 2), ("43", 2), ("44", 0)]),
        )
        .await
        .unwrap();
        input.color = Some("Putih".into());
        batch(&mut c, 1, "create", &input, &lines(&[("40", 1)]))
            .await
            .unwrap();
        input.color = Some("Kopi".into());
        let page = |offset| {
            serde_json::from_value(serde_json::json!({"limit":1,"offset":offset})).unwrap()
        };
        let first = queries::read(&db.pool, "models", &page(0)).await.unwrap();
        assert_eq!(first[0]["name"], "A MF 202 Kopi");
        assert_eq!(first[0]["stock"], 8);
        let variants: Vec<serde_json::Value> =
            serde_json::from_str(first[0]["variants_json"].as_str().unwrap()).unwrap();
        assert_eq!(variants.len(), 5);
        assert_eq!(
            queries::read(&db.pool, "models", &page(1)).await.unwrap()[0]["name"],
            "A MF 202 Putih"
        );
        assert_eq!(
            queries::read(&db.pool, "models_count", &page(0))
                .await
                .unwrap()[0]["count"],
            2
        );
        input.note = Some("fixture".into());
        batch(
            &mut c,
            1,
            "IN",
            &input,
            &lines(&[("40", 2), ("41", 3), ("45", 1)]),
        )
        .await
        .unwrap();
        let before: i64 = sqlx::query_scalar("SELECT count(*) FROM transactions")
            .fetch_one(&mut *c)
            .await
            .unwrap();
        let failure = batch(&mut c, 1, "OUT", &input, &lines(&[("40", 2), ("45", 2)]))
            .await
            .unwrap_err();
        assert!(failure.contains("45"));
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM transactions")
                .fetch_one(&mut *c)
                .await
                .unwrap(),
            before
        );
        batch(&mut c, 1, "OUT", &input, &lines(&[("40", 3), ("45", 1)]))
            .await
            .unwrap();
        drop(c);
        db.pool.close().await;
        drop(db);
        let db = Database::open(dir.path(), "stock.db").await.unwrap();
        let model = &queries::read(&db.pool, "models", &page(0)).await.unwrap()[0];
        assert_eq!(model["stock"], 10);
        let rows: Vec<serde_json::Value> =
            serde_json::from_str(model["variants_json"].as_str().unwrap()).unwrap();
        assert_eq!(
            rows.iter()
                .map(|r| r["stock"].as_i64().unwrap())
                .sum::<i64>(),
            10
        );
    });
}

#[test]
fn mixed_stock_batch_is_atomic_and_persists_shared_details() {
    use crate::inventory::{save_stock_batch, StockLine};
    use serde_json::json;
    tauri::async_runtime::block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let db = fixture(dir.path()).await;
        let box_id = product(&db, "Box", "A", 10).await;
        let shoe_id = product(&db, "B Model Black Size 40", "B", 10).await;
        let mut c = db.pool.acquire().await.unwrap();
        sqlx::query("UPDATE brands SET calculation_type='SIZE' WHERE name='B'")
            .execute(&mut *c)
            .await
            .unwrap();
        sqlx::query("UPDATE products SET brand_type='Model',color='Black',size='40' WHERE id=?")
            .bind(shoe_id)
            .execute(&mut *c)
            .await
            .unwrap();
        let items: Vec<StockLine> = serde_json::from_value(json!([
            {"product_id":box_id, "qty":3},
            {"product_id":shoe_id, "sizes":[{"size":"40","qty":2},{"size":"41","qty":1}]}
        ]))
        .unwrap();
        save_stock_batch(&mut c, 1, "IN", "2026-02-01", "penerimaan", &items)
            .await
            .unwrap();
        save_stock_batch(&mut c, 1, "OUT", "2026-02-02", "pengiriman", &items)
            .await
            .unwrap();
        assert!(
            save_stock_batch(&mut c, 1, "OUT", "2026-02-03", "gagal", &items)
                .await
                .is_err()
        );
        drop(c);
        db.pool.close().await;
        drop(db);
        let db = Database::open(dir.path(), "stock.db").await.unwrap();
        assert_eq!(state(&db, box_id).await, (10, 3));
        assert_eq!(state(&db, shoe_id).await, (10, 3));
        let counts: Vec<(String,String,i64)> = sqlx::query_as(
            "SELECT date(created_at),note,count(*) FROM transactions WHERE is_opening=0 GROUP BY created_at,note ORDER BY created_at"
        ).fetch_all(&db.pool).await.unwrap();
        assert_eq!(
            counts,
            vec![
                ("2026-02-01".into(), "penerimaan".into(), 3),
                ("2026-02-02".into(), "pengiriman".into(), 3)
            ]
        );
    });
}

#[test]
fn product_batch_creates_openings_together_and_rolls_back_on_duplicate() {
    use crate::inventory::{create_products, ProductEntry};
    use serde_json::json;
    tauri::async_runtime::block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let db = fixture(dir.path()).await;
        let mut c = db.pool.acquire().await.unwrap();
        sqlx::query("UPDATE brands SET calculation_type='SIZE' WHERE name='B'")
            .execute(&mut *c)
            .await
            .unwrap();
        let box_row = json!({"input":{"name":"A Merah","brand":"A","color":"Merah","stock":12,"min_stock":3}});
        let size_row = json!({"input":{"name":"B X Hitam","brand":"B","brand_type":"X","color":"Hitam"},
                              "sizes":[{"size":"40","qty":4},{"size":"41","qty":0}]});
        let bad: Vec<ProductEntry> =
            serde_json::from_value(json!([box_row, size_row, box_row])).unwrap();
        assert!(create_products(&mut c, 1, bad, "2026-11-16", "uji")
            .await
            .is_err());
        let counts: (i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM products), (SELECT count(*) FROM transactions)",
        )
        .fetch_one(&mut *c)
        .await
        .unwrap();
        assert_eq!(counts, (0, 0));
        let good = serde_json::from_value(json!([box_row, size_row])).unwrap();
        create_products(&mut c, 1, good, "2026-11-16", "uji")
            .await
            .unwrap();
        drop(c);
        db.pool.close().await;
        drop(db);
        let reopened = Database::open(dir.path(), "stock.db").await.unwrap();
        let rows: Vec<(String,i64,Option<i64>)> = sqlx::query_as(
            "SELECT p.name,p.stock,t.qty FROM products p LEFT JOIN transactions t ON t.product_id=p.id
             AND t.type='IN' AND t.is_opening=1 AND date(t.created_at)='2026-11-16' AND t.note='uji' ORDER BY p.id"
        ).fetch_all(&reopened.pool).await.unwrap();
        assert_eq!(
            rows,
            vec![
                ("A Merah".into(), 12, Some(12)),
                ("B X Hitam Size 40".into(), 4, Some(4)),
                ("B X Hitam Size 41".into(), 0, None)
            ]
        );
    });
}
