import { sizeLines, type SizeValues } from '@/repositories/ProductRepo';
import { SizeGrid } from '@/components/common/SizeGrid';
import { variants } from '@/repositories/ProductRepo';
import type { StockLine } from '@/repositories/TransactionRepo';
import { totalQuantity } from '@/lib/quantity';
import { usePagedQuery } from '@/hooks/usePagedQuery';
import { useState, useCallback, useRef } from 'react';
import { PackagePlus, PackageMinus } from 'lucide-react';
import { ask } from '@tauri-apps/plugin-dialog';
import { format } from 'date-fns';
import { useTransactionStore, useAuthStore } from '@/stores';
import { ProductRepo, TransactionRepo } from '@/repositories';
import type { Product, TransactionWithProduct } from '@/types/database';
import { exportToExcel } from '@/utils/excel';
import { ConfirmDialog } from '@/components/ui/confirm-dialog';
import { ProductFilter } from '@/components/common';
import { StockTransactionForm } from '@/components/transactions/StockTransactionForm';
import { StockTransactionTable } from '@/components/transactions/StockTransactionTable';

interface StockTransactionPageProps {
    type: 'IN' | 'OUT';
}

export function StockTransactionPage({ type }: StockTransactionPageProps) {
    const { user } = useAuthStore();
    const { updateTransaction, isLoading: isSaving } = useTransactionStore();

    // Form state
    const [date, setDate] = useState(format(new Date(), 'yyyy-MM-dd'));
    const [searchKeyword, setSearchKeyword] = useState('');
    const [searchResults, setSearchResults] = useState<Product[]>([]);
    const [selectedProduct, setSelectedProduct] = useState<Product | null>(null);
    const [boxQty, setBoxQty] = useState<number>(0);
    const [sizes,setSizes] = useState<SizeValues>({});
    const [pcsQty, setPcsQty] = useState<number>(0);
    const [note, setNote] = useState('');
    const [showResults, setShowResults] = useState(false);
    const [isSearching, setIsSearching] = useState(false);
    const [editingTransaction, setEditingTransaction] = useState<TransactionWithProduct | null>(null);

    const [queued, setQueued] = useState<{ line: StockLine; name: string; amount: string }[]>([]);
    const [savingBatch, setSavingBatch] = useState(false);

    // Table state

    const [tableSearch, setTableSearch] = useState('');
    const [startDate, setStartDate] = useState('');
    const [endDate, setEndDate] = useState('');
    const [tableFilter, setTableFilter] = useState<ProductFilter>({ brand: '', brandType: '', typeNumber: '', color: '' });

    // Confirm Dialog State
    const [confirmDialog, setConfirmDialog] = useState<{
        isOpen: boolean;
        message: string;
        onConfirm: () => void;
    }>({ isOpen: false, message: '', onConfirm: () => { } });

    const showConfirm = useCallback((message: string, onConfirm: () => void) => {
        setConfirmDialog({ isOpen: true, message, onConfirm });
    }, []);

    const closeConfirm = useCallback(() => {
        setConfirmDialog({ isOpen: false, message: '', onConfirm: () => { } });
    }, []);

    const [range, setRange] = useState({ start: '', end: '' });
    const filter = { ...range, kind: type, keyword: tableSearch, brand: tableFilter.brand, brand_type: tableFilter.brandType, type_number: tableFilter.typeNumber, color: tableFilter.color };
    const page = usePagedQuery<TransactionWithProduct>('history', filter, 25);
    const loadTransactions = page.refresh;
    const handleFilter = () => setRange({ start: startDate, end: endDate });
    const handleResetFilter = () => { setStartDate(''); setEndDate(''); setRange({ start: '', end: '' }); };
    const pending = useRef(false);
    // Search handler
    const handleSearch = useCallback(async () => {
        if (!searchKeyword.trim()) return;

        setIsSearching(true);
        try {
            const results = await ProductRepo.models(searchKeyword);
            setSearchResults(results);
            setShowResults(true);
        } finally {
            setIsSearching(false);
        }
    }, [searchKeyword]);

    // Select product
    const handleSelectProduct = useCallback((product: Product) => {
        setSizes({});
        setSelectedProduct(product);
        setBoxQty(0);
        setPcsQty(0);
        setSearchKeyword(product.name);
        setShowResults(false);
        setSearchResults([]);
    }, []);

    const clearSelection = useCallback(() => {
        setSearchKeyword('');
        setSearchResults([]);
        setSelectedProduct(null);
        setSizes({});
        setBoxQty(0);
        setPcsQty(0);
        setShowResults(false);
    }, []);

    const handleReset = useCallback(() => {
        clearSelection();
        setQueued([]);
        setDate(format(new Date(), 'yyyy-MM-dd'));
        setNote('');
        setEditingTransaction(null);
    }, [clearSelection]);

    // Handle Edit button click from table
    const handleEditTransaction = useCallback(async (transaction: TransactionWithProduct) => {
        if (pending.current) return;
        if (queued.length) {
            alert('Simpan atau batalkan daftar produk sebelum mengedit riwayat.');
            return;
        }
        // Fetch full product details first
        try {
            const product = await ProductRepo.getProductById(transaction.product_id);
            if (product) {
                setEditingTransaction(transaction);
                const historicalProduct = {
                    ...product,
                    calculation_type: transaction.calculation_type ?? product.calculation_type,
                    pcs_per_box: transaction.pcs_per_box ?? product.pcs_per_box,
                };
                setSelectedProduct(historicalProduct);
                setSearchKeyword(product.name);
                setDate(transaction.created_at.slice(0, 10) || format(new Date(), 'yyyy-MM-dd'));
                
                const pcsPerBox = historicalProduct.pcs_per_box || 10;
                const isSizeProduct = historicalProduct.calculation_type === 'SIZE';
                if (!isSizeProduct && pcsPerBox > 1) {
                    setBoxQty(Math.floor(transaction.qty / pcsPerBox));
                    setPcsQty(transaction.qty % pcsPerBox);
                } else {
                    setBoxQty(0);
                    setPcsQty(transaction.qty);
                }
                
                setNote(transaction.note || '');
                // Scroll to top
                window.scrollTo({ top: 0, behavior: 'smooth' });
            }
        } catch (error) {
            console.error("Failed to load product for edit", error);
            alert("Gagal memuat detail produk untuk diedit");
        }
    }, [queued.length]);

    const currentLine = () => {
      if (!selectedProduct) throw new Error('Pilih produk terlebih dahulu.');
      const product = selectedProduct;
      let line: StockLine;
      let amount: string;
      if (product.variants_json) {
        const entries = sizeLines(sizes);
        const available = variants(product);
        for (const { size, qty } of entries) {
          if (qty <= 0) throw new Error(`Jumlah ukuran ${size} harus positif.`);
          if (type === 'OUT' && qty > (available.find(p => p.size === size)?.stock ?? 0)) {
            throw new Error(`Stok ukuran ${size} tidak mencukupi.`);
          }
        }
        line = { product_id: product.id, sizes: entries };
        amount = entries.map(({ size, qty }) => `Uk. ${size}: ${qty} pasang`).join(', ');
      } else {
        const qty = totalQuantity(product.calculation_type ?? 'BOX', product.pcs_per_box || 10, boxQty, pcsQty);
        if (!Number.isSafeInteger(qty) || qty <= 0) throw new Error('Jumlah harus lebih dari 0.');
        if (type === 'OUT' && qty > product.stock) throw new Error(`Stok tersedia ${product.stock}.`);
        line = { product_id: product.id, qty };
        amount = `${qty} ${product.calculation_type === 'SIZE' ? 'pasang' : 'pcs'}`;
      }
      return { line, name: product.name, amount };
    };

    const addLine = () => {
      try {
        const item = currentLine();
        setQueued(items => [...items, item]);
        clearSelection();
      } catch (error) {
        alert(String(error));
      }
    };

    const handleSubmit = async () => {
        const trimmedNote = note.trim();
        if (!trimmedNote && (!editingTransaction || editingTransaction.note?.trim())) {
            alert('Penanggung Jawab/Catatan tidak boleh kosong!');
            return;
        }
        if (!user) {
            alert('User tidak ditemukan!');
            return;
        }

        if (pending.current) return;
        pending.current = true;
        try {
            if (editingTransaction && selectedProduct) {
                const totalQty = totalQuantity(selectedProduct.calculation_type ?? 'BOX', selectedProduct.pcs_per_box || 10, boxQty, pcsQty);
                if (!Number.isSafeInteger(totalQty) || totalQty <= 0) throw new Error('Jumlah harus lebih dari 0.');
                const changes = {
                    id: editingTransaction.id,
                    qty: totalQty === editingTransaction.qty ? undefined : totalQty,
                    note: trimmedNote === (editingTransaction.note ?? '').trim() ? undefined : trimmedNote,
                    created_at: date === editingTransaction.created_at.slice(0, 10) ? undefined : date,
                };
                let success = await updateTransaction(changes);
                if (!success) {
                    const review = /^DATE_BALANCE:(\d+):(\d+)$/.exec(useTransactionStore.getState().error ?? '');
                    if (review) {
                        const [before, after] = review.slice(1).map(Number);
                        const approved = await ask(
                            `Perubahan urutan transaksi mengubah stok saat ini dari ${before} menjadi ${after}. Simpan perubahan tanggal?`,
                            { title: 'Periksa saldo stok', kind: 'warning' },
                        );
                        if (!approved) return;
                        success = await updateTransaction({ ...changes, approved_date_balance: [before, after] });
                    }
                }

                if (success) {
                    alert('Transaksi berhasil diupdate!');
                    handleReset();
                    loadTransactions();
                } else {
                    alert(useTransactionStore.getState().error?.startsWith('DATE_BALANCE:') ? 'Saldo berubah lagi. Periksa dan ulangi update.' : useTransactionStore.getState().error || 'Gagal mengupdate transaksi!');
                }
            } else {
                if (!date) throw new Error('Pilih tanggal transaksi.');
                if (!selectedProduct && searchKeyword.trim()) throw new Error('Pilih produk dari hasil pencarian atau kosongkan pencarian.');
                const items = selectedProduct ? [...queued, currentLine()] : queued;
                if (!items.length) throw new Error('Pilih minimal satu produk.');
                setSavingBatch(true);
                await TransactionRepo.saveBatch(type, date, trimmedNote, items.map(item => item.line));
                handleReset();
                loadTransactions();
                alert(type === 'IN' ? 'Stok masuk berhasil disimpan!' : 'Stok keluar berhasil disimpan!');
            }
        } catch (error) {
            alert(String(error));
        } finally {
            pending.current = false;
            setSavingBatch(false);
        }
    };

    const handleDeleteTransaction = useCallback(async (id: number) => {
        showConfirm('Apakah Anda yakin ingin menghapus transaksi ini? Stok akan dikembalikan.', async () => {
            try {
                const success = await TransactionRepo.deleteTransaction(id);
                if (success) {
                    alert('Transaksi berhasil dihapus.');
                    loadTransactions();
                } else {
                    alert('Gagal menghapus transaksi.');
                }
            } catch (error) {
                console.error("Failed to delete transaction", error);
                alert('Terjadi kesalahan saat menghapus transaksi.');
            }
            closeConfirm();
        });
    }, [showConfirm, loadTransactions, closeConfirm]);

    const handleExport = async () => {
        try {
        const dataToExport = (await TransactionRepo.list(filter)).map(tx => ({
            'Tanggal': format(new Date(tx.created_at), 'dd/MM/yyyy HH:mm'),
            'Nama Produk': tx.product_name,
            'Brand': tx.brand || '-',
            'Tipe': tx.brand_type || '-',
            'No Tipe': tx.type_number || '-',
            'Warna': tx.color || '-',
            'Jumlah': type === 'IN' ? tx.qty : -tx.qty,
            'Satuan': tx.calculation_type === 'SIZE' ? 'Pasang' : 'Pcs',
            'Stok Setelah': tx.current_stock_snapshot,
            'User': tx.username || '-',
            'Catatan': tx.note || '-',
        }));

        exportToExcel(dataToExport, `stok_${type.toLowerCase()}_${format(new Date(), 'yyyyMMdd')}`);
        } catch (error) { alert(String(error)); }
    };

    const isStockIn = type === 'IN';

    return (
        <div className="space-y-6">
            {/* Header */}
            <div className="flex justify-between items-start">
                <div>
                    <h1 className="text-2xl font-bold flex items-center gap-2">
                        {isStockIn ? (
                            <PackagePlus className="h-6 w-6 text-green-600" />
                        ) : (
                            <PackageMinus className="h-6 w-6 text-orange-600" />
                        )}
                        {isStockIn ? 'Stok Masuk' : 'Stok Keluar'}
                    </h1>
                    <p className="text-gray-500 text-sm mt-1">
                        {isStockIn ? 'Catat barang yang masuk ke gudang' : 'Catat barang yang keluar dari gudang'}
                    </p>
                </div>
            </div>

            <StockTransactionForm
                type={type}
                date={date}
                setDate={setDate}
                searchKeyword={searchKeyword}
                setSearchKeyword={value => {
                  if (selectedProduct) clearSelection();
                  setSearchKeyword(value);
                }}
                searchResults={searchResults}
                showResults={showResults}
                isSearching={isSearching}
                onSearch={handleSearch}
                onSelectProduct={handleSelectProduct}
                selectedProduct={selectedProduct}
                sizeGrid={selectedProduct?.variants_json && !editingTransaction ? <SizeGrid values={sizes} onChange={setSizes} products={variants(selectedProduct)} outgoing={type==='OUT'} /> : undefined}
                boxQty={boxQty}
                setBoxQty={setBoxQty}
                pcsQty={pcsQty}
                setPcsQty={setPcsQty}
                note={note}
                setNote={setNote}
                onSubmit={handleSubmit}
                onReset={handleReset}
                queued={queued}
                onAddLine={addLine}
                onClearSelection={clearSelection}
                onRemoveLine={index => setQueued(items => items.filter((_, i) => i !== index))}
                isSaving={isSaving || savingBatch}
                isEditing={!!editingTransaction}
            />

            <StockTransactionTable
                type={type}
                data={page.rows}
                totalItems={page.total}
                currentPage={page.page}
                setCurrentPage={page.setPage}
                tableSearch={tableSearch}
                setTableSearch={setTableSearch}
                startDate={startDate}
                setStartDate={setStartDate}
                endDate={endDate}
                setEndDate={setEndDate}
                onFilter={handleFilter}
                onResetFilter={handleResetFilter}
                onProductFilterChange={setTableFilter}
                onExport={handleExport}
                onEdit={handleEditTransaction}
                onDelete={handleDeleteTransaction}
            />

            {page.error && <p role="alert">{page.error}</p>}
            <ConfirmDialog
                isOpen={confirmDialog.isOpen}
                message={confirmDialog.message}
                onConfirm={confirmDialog.onConfirm}
                onCancel={closeConfirm}
            />
        </div>
    );
}
