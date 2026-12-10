import { variants } from '@/repositories/ProductRepo';
import { usePagedQuery } from '@/hooks/usePagedQuery';
import { PageControls } from '@/components/common/PageControls';
import { useState } from 'react';
import { useProductStore } from '@/stores';
import { useProductForm } from '@/hooks';
import { VirtualTable, SearchInput, ProductFormModal, ProductFilterBar } from '@/components/common';
import type { ProductFilter } from '@/components/common';
import { ConfirmDialog } from '@/components/ui/confirm-dialog';
import { Button } from '@/components/ui/button';
import { Plus, Package, Pencil, Trash2 } from 'lucide-react';
import type { Product } from '@/types/database';

export function ProductList() {
  const isLoading = useProductStore(s => s.isLoading);
  const revision = useProductStore(s => s.revision);
  const [keyword, setKeyword] = useState('');
  const {
    showModal,
    savingBatch,
    setShowModal,
    isEditing,
    formData,
    setFormData,
    handleAddNew,
    handleEdit,
    handleSubmit,
    handleDeleteProduct
  } = useProductForm();

  // Confirm Dialog State
  const [confirmDialog, setConfirmDialog] = useState<{
    isOpen: boolean;
    message: string;
    onConfirm: () => void;
  }>({ isOpen: false, message: '', onConfirm: () => {} });

  const showConfirm = (message: string, onConfirm: () => void) => {
    setConfirmDialog({ isOpen: true, message, onConfirm });
  };

  const closeConfirm = () => {
    setConfirmDialog({ isOpen: false, message: '', onConfirm: () => {} });
  };

  // Filter state
  const [productFilter, setProductFilter] = useState<ProductFilter>({ brand: '', brandType: '', typeNumber: '', color: '' });

  const page = usePagedQuery<Product>('models', { keyword, brand: productFilter.brand, brand_type: productFilter.brandType, type_number: productFilter.typeNumber, color: productFilter.color }, 50, revision);
  const filteredProducts = page.rows;

  const [expanded,setExpanded] = useState<number | null>(null);
  const model = filteredProducts.find(p=>p.id===expanded && p.variants_json);
  const columns = [
    { key: 'name' as const, header: 'Nama Produk', width: 250, render: (_:unknown,row:Product) => row.variants_json ? <button className="text-left underline" aria-expanded={expanded===row.id} onClick={()=>setExpanded(expanded===row.id ? null : row.id)}>{row.name}</button> : row.name },
    { key: 'brand' as const, header: 'Brand', width: 120 },
    { key: 'brand_type' as const, header: 'Tipe', width: 90 },
    { key: 'type_number' as const, header: 'No. Tipe', width: 90 },
    { key: 'color' as const, header: 'Warna', width: 70 },
    { 
      key: 'box_quantity', 
      header: 'Box', 
      width: 80, 
      align: 'right' as const,
      render: (_: unknown, row: Product) => {
        const stock = row.stock;
        const pcsPerBox = row.pcs_per_box || 1;
        const isSizeType = row.calculation_type === 'SIZE';
        
        return (
          <div>
            {isSizeType ? '-' : new Intl.NumberFormat('id-ID', { maximumFractionDigits: 2 }).format(stock / pcsPerBox)}
          </div>
        );
      }
    },
    { 
      key: 'stock' as const, 
      header: 'Stok', 
      width: 100,
      align: 'right' as const,
      render: (value: unknown, row: Product) => {
        const stock = value as number;
        const isLow = stock <= row.min_stock;
        
        return (
          <div className={isLow ? 'text-red-600 font-bold' : ''}>
             {stock} {row.calculation_type === 'SIZE' ? 'Pasang' : 'Pcs'}
          </div>
        );
      }
    },
    { key: 'min_stock' as const, header: 'Min Stok', width: 80, align: 'right' as const, render: (_:unknown,row:Product)=>row.variants_json ? 'Per ukuran' : row.min_stock },
    // Action column
    {
      key: 'actions' as const,
      header: 'Aksi',
      width: 100,
      align: 'center' as const,
      render: (_value: unknown, row: Product) => (
        row.variants_json ? <Button variant="ghost" onClick={()=>setExpanded(expanded===row.id ? null : row.id)}>Ukuran</Button> : <div className="flex items-center justify-center gap-1">
          <Button
            variant="ghost"
            size="icon"
            className="h-8 w-8 text-blue-600 hover:text-blue-700 hover:bg-blue-50"
            onClick={(e) => {
              e.stopPropagation();
              handleEdit(row);
            }}
          >
            <Pencil className="h-4 w-4" />
          </Button>
          <Button
            variant="ghost"
            size="icon"
            className="h-8 w-8 text-red-600 hover:text-red-700 hover:bg-red-50"
            onClick={(e) => {
              e.stopPropagation();
              showConfirm(`Yakin ingin menghapus produk "${row.name}"?`, async () => {
                await handleDeleteProduct(row.id);
                closeConfirm();
              });
            }}
          >
            <Trash2 className="h-4 w-4" />
          </Button>
        </div>
      )
    },
  ];

  const handleSearch = (keyword: string) => {
    setKeyword(keyword);
  };


  return (
    <div className="space-y-4">
      {/* Header */}
      <div className="flex justify-between items-center">
        <div>
          <h1 className="text-2xl font-bold flex items-center gap-2">
            <Package className="h-6 w-6 text-blue-600" />
            Daftar Produk
          </h1>
          <p className="text-gray-500 text-sm mt-1">
            {page.total} produk ditemukan
          </p>
        </div>
        <Button onClick={handleAddNew} variant="outline">
          <Plus className="mr-2 h-4 w-4" />
          Tambah Produk
        </Button>
      </div>

      {/* Search */}
      <SearchInput 
        onSearch={handleSearch} 
        placeholder="Cari nama, brand, atau tipe produk..."
        className="max-w-md"
      />

      {/* Filter Dropdowns */}
      <ProductFilterBar onFilterChange={setProductFilter} />

      {/* Table */}
      <VirtualTable
        data={filteredProducts}
        onRowClick={row => { if (row.variants_json) setExpanded(expanded===row.id ? null : row.id); }}
        columns={columns}
        highlightLowStock={true}
        emptyMessage="Tidak ada produk ditemukan"
      />

      {model && <section className="space-y-2 rounded border p-3"><h2 className="font-medium">{model.name} - Rincian ukuran</h2>
        <VirtualTable data={variants(model)} columns={[
          {key:'size',header:'Ukuran',width:90},
          ...columns.filter(col => ['stock','min_stock','actions'].includes(col.key)),
        ]} highlightLowStock />
      </section>}
      <PageControls {...page} />
      {/* Modal */}
      {showModal && <ProductFormModal
        isOpen={showModal}
        onClose={() => setShowModal(false)}
        isEditing={isEditing}
        formData={formData}
        setFormData={setFormData}
        onSubmit={handleSubmit}
        onDelete={() => showConfirm('Yakin ingin menghapus produk ini?', async () => {
          await handleDeleteProduct();
          closeConfirm();
        })}
        isLoading={isLoading || savingBatch}
      />}

      {/* Confirm Dialog */}
      <ConfirmDialog
        isOpen={confirmDialog.isOpen}
        message={confirmDialog.message}
        onConfirm={confirmDialog.onConfirm}
        onCancel={closeConfirm}
      />
    </div>
  );
}
