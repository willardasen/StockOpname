import { ProductRepo, sizeLines, type SizeValues } from '@/repositories/ProductRepo';
import { SizeGrid } from './SizeGrid';
import type { ProductEntry } from '@/repositories/ProductRepo';
import { formatQuantity as formatNumber, parseQuantity as parseNumber } from '@/lib/quantity';
import { useEffect, useMemo, useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Edit, Trash2, X, Plus } from 'lucide-react';
import type { CreateProductInput } from '@/types/database';
import { useBrandStore } from '@/stores';

interface ProductFormModalProps {
  isOpen: boolean;
  onClose: () => void;
  isEditing: boolean;
  formData: CreateProductInput;
  setFormData: (data: CreateProductInput) => void;
  onSubmit: (entries: ProductEntry[]) => Promise<void>;
  onDelete: () => void;
  isLoading: boolean;
}

function variantNames(entry: ProductEntry) {
  return entry.sizes?.map(line => `${entry.input.name} Size ${line.size.trim()}`) ?? [entry.input.name];
}

export function ProductFormModal({
  isOpen,
  onClose,
  isEditing,
  formData,
  setFormData,
  onSubmit,
  onDelete,
  isLoading
}: ProductFormModalProps) {
  const { 
    brands, 
    brandTypes, 
    typeNumbers, 
    colors,
    loadAll 
  } = useBrandStore();



  useEffect(() => {
    if (isOpen) {
      loadAll();
    }
  }, [isOpen, loadAll]);

  // Derived state for filtering
  const selectedBrandObj = brands.find(b => b.name.toLowerCase().trim() === (formData.brand || '').toLowerCase().trim());
  const selectedBrandId = selectedBrandObj?.id;
  const pcsPerBox = selectedBrandObj?.pcs_per_box || 1;
  const [sizes,setSizes] = useState<SizeValues>({});
  const [queued, setQueued] = useState<ProductEntry[]>([]);
  const checkingRef = useRef(false);
  const [checking, setChecking] = useState(false);
  const isShoeSize = selectedBrandObj?.calculation_type === 'SIZE';

  const filteredBrandTypes = useMemo(() => {
    if (!selectedBrandId) return [];
    return brandTypes.filter(bt => bt.brand_id === selectedBrandId);
  }, [brandTypes, selectedBrandId]);


  const filteredTypeNumbers = useMemo(() => {
    if (!selectedBrandId) return [];
    return typeNumbers.filter(tn => tn.brand_id === selectedBrandId);
  }, [typeNumbers, selectedBrandId]);


  const productName = [
    selectedBrandObj?.name || formData.brand,
    formData.brand_type,
    formData.type_number,
    formData.color,
    formData.size && `Size ${formData.size}`,
  ].filter(Boolean).join(' ') || formData.name;

  const handleBrandChange = (e: React.ChangeEvent<HTMLSelectElement>) => {
      setSizes({});
      const newBrand = e.target.value;
      // Reset dependent fields when brand changes
      setFormData({ 
          ...formData, 
          brand: newBrand,
          brand_type: '', // Reset
          type_number: '', // Reset
          size: '' // Reset
      });
  };
  const currentEntry = (): ProductEntry => {
    const { brand, brand_type, type_number, color, size, stock, min_stock } = formData;
    if (!brand || !color) throw new Error('Pilih brand dan warna produk.');
    if (![stock, min_stock].every(n => Number.isSafeInteger(n) && Number(n) >= 0)) {
      throw new Error('Masukkan jumlah bulat yang valid.');
    }
    if (isShoeSize && !isEditing && !brand_type && !type_number) {
      throw new Error('Pilih tipe atau nomor tipe untuk produk per ukuran.');
    }
    return {
      input: { name: productName, brand, brand_type, type_number, color, size, stock, min_stock },
      sizes: isShoeSize && !isEditing ? sizeLines(sizes) : undefined,
    };
  };

  const addToList = async () => {
    if (checkingRef.current) return;
    checkingRef.current = true;
    setChecking(true);
    try {
      const entry = currentEntry();
      const queuedNames = new Set(queued.flatMap(variantNames).map(name => name.trim().toLowerCase()));
      const duplicate = variantNames(entry).find(name => queuedNames.has(name.trim().toLowerCase()));
      if (duplicate) throw new Error(`${duplicate} sudah ada di daftar sementara.`);
      await ProductRepo.checkEntry(entry);
      setQueued(items => [...items, entry]);
      setSizes({});
      setFormData({
        name: '', brand: '', brand_type: '', type_number: '', color: '', size: '',
        stock: 0, min_stock: 5, transaction_date: formData.transaction_date, note: formData.note,
      });
    } catch (error) {
      alert(String(error));
    } finally {
      checkingRef.current = false;
      setChecking(false);
    }
  };

  const handleSubmit = async (event: React.FormEvent) => {
    event.preventDefault();
    if (checkingRef.current) return;
    try {
      if (isEditing) {
        await onSubmit([currentEntry()]);
        return;
      }
      const hasDraft = formData.brand || formData.color || formData.stock !== 0 || formData.min_stock !== 5;
      const entries = !queued.length || hasDraft ? [...queued, currentEntry()] : queued;
      await onSubmit(entries);
    } catch (error) {
      alert(String(error));
    }
  };

  if (!isOpen) return null;

  const selectClass = "flex h-10 w-full items-center justify-between rounded-md border border-input bg-background px-3 py-2 text-sm ring-offset-background placeholder:text-muted-foreground focus:outline-none focus:ring-2 focus:ring-ring focus:ring-offset-2 disabled:cursor-not-allowed disabled:opacity-50";

  return (
    <div className="fixed inset-0 bg-black/50 flex items-center justify-center z-50">
      <Card className="w-full max-w-lg mx-4 max-h-[90vh] overflow-auto">
        <CardHeader className="flex flex-row items-center justify-between">
          <CardTitle>{isEditing ? 'Edit Produk' : 'Tambah Produk Baru'}</CardTitle>
          <Button variant="ghost" size="icon" disabled={isLoading || checking} onClick={onClose}>
            <X className="h-4 w-4 cursor-pointer hover:bg-red-500 hover:text-white rounded-full" />
          </Button>
        </CardHeader>
        <CardContent>
          <form onSubmit={handleSubmit}>
            <fieldset disabled={isLoading || checking} className="space-y-4">
            <div className="grid grid-cols-2 gap-4 border-b pb-4">
              <div className="col-span-2 sm:col-span-1">
                <Label htmlFor="transaction_date">Tanggal Stok Masuk</Label>
                <Input
                  id="transaction_date"
                  type="date"
                  required
                  value={formData.transaction_date || ''}
                  onChange={(e) => setFormData({ ...formData, transaction_date: e.target.value })}
                  className="relative [&::-webkit-calendar-picker-indicator]:absolute [&::-webkit-calendar-picker-indicator]:right-3 [&::-webkit-calendar-picker-indicator]:cursor-pointer"
                />
              </div>

              <div className="col-span-2">
                <Label htmlFor="note">Catatan (Opsional)</Label>
                <Input
                  id="note"
                    type="text"
                    value={formData.note || ''}
                    onChange={(e) => setFormData({ ...formData, note: e.target.value })}
                  placeholder="Stok Awal"
                />
              </div>

            </div>
            <div className="grid grid-cols-2 gap-4">
              <div className="col-span-2">
                <Label htmlFor="name">Nama Produk (Auto-Generated)</Label>
                <Input
                  id="name"
                  value={productName}
                  required
                  readOnly 
                  className="bg-gray-100 text-gray-700 font-medium"
                />
              </div>
              
              {/* Brand Select */}
              <div className="col-span-2 sm:col-span-1">
                <Label htmlFor="brand">Brand</Label>
                <select
                  id="brand"
                  className={selectClass}
                  value={formData.brand || ''}
                  onChange={handleBrandChange}
                >
                  <option value="">Pilih Brand</option>
                  {brands.map(b => (
                    <option key={b.id} value={b.name}>{b.name}</option>
                  ))}
                </select>
              </div>

               {/* Brand Type Select */}
              <div className="col-span-2 sm:col-span-1">
                <Label htmlFor="brand_type">Tipe Brand</Label>
                <select
                  id="brand_type"
                  className={selectClass}
                  value={formData.brand_type || ''}
                  onChange={(e) => setFormData({ ...formData, brand_type: e.target.value })}
                  disabled={!formData.brand}
                >
                  <option value="">Pilih Tipe (Opsional)</option>
                  {filteredBrandTypes.length > 0 ? (
                      filteredBrandTypes.map(t => (
                        <option key={t.id} value={t.name}>{t.name}</option>
                      ))
                  ) : (
                      <option value="" disabled>Tidak ada tipe untuk brand ini</option>
                  )}
                </select>
              </div>

               {/* Type Number Select */}
              <div className="col-span-2 sm:col-span-1">
                <Label htmlFor="type_number">No. Tipe</Label>
                 <select
                  id="type_number"
                  className={selectClass}
                  value={formData.type_number || ''}
                  onChange={(e) => setFormData({ ...formData, type_number: e.target.value })}
                   disabled={!formData.brand}
                >
                  <option value="">Pilih No. Tipe (Opsional)</option>
                  {filteredTypeNumbers.length > 0 ? (
                      filteredTypeNumbers.map(n => (
                        <option key={n.id} value={n.name}>{n.name}</option>
                      ))
                  ) : (
                      <option value="" disabled>Tidak ada no. tipe untuk brand ini</option>
                  )}
                </select>
              </div>

                {/* Color Select */}
              <div className="col-span-2 sm:col-span-1">
                <Label htmlFor="color">Warna</Label>
                <select
                  id="color"
                  className={selectClass}
                  value={formData.color || ''}
                  onChange={(e) => setFormData({ ...formData, color: e.target.value })}
                >
                  <option value="">Pilih Warna</option>
                   {colors?.map(c => (
                    <option key={c.id} value={c.name}>{c.name}</option>
                  ))}
                </select>
              </div>

              {/* Size Input - only for shoe-size brands */}
              {isShoeSize && isEditing && (
                <div className="col-span-2 sm:col-span-1">
                  <Label htmlFor="size">No. Sepatu / Size</Label>
                  <Input
                    id="size"
                    placeholder="Contoh: 39, 40, 41"
                    value={formData.size || ''}
                    onChange={(e) => setFormData({ ...formData, size: e.target.value })}
                  />
                </div>
              )}

              <div className="col-span-2 sm:col-span-1">
                <Label htmlFor="min_stock">Min Stok</Label>
                <Input
                  id="min_stock"
                  type="text"
                  inputMode="numeric"
                  value={formatNumber(formData.min_stock)}
                  onChange={(e) => setFormData({ ...formData, min_stock: parseNumber(e.target.value) })}
                  placeholder="0"
                  className="placeholder:text-muted-foreground"
                />
              </div>

              <div className={isShoeSize && !isEditing ? "col-span-2" : "col-span-2 sm:col-span-1"}>
                <Label htmlFor="stock">Stok {isEditing && <span className="text-xs text-muted-foreground">(Read-only)</span>}</Label>
                <Input
                  id="stock"
                  type="hidden"
                  value={formData.stock}
                />
                {isShoeSize && !isEditing ? <SizeGrid values={sizes} onChange={setSizes}/> : isShoeSize ? (
                  /* SIZE brand: single Pasang input */
                  <div>
                    <Input
                      id="stock_pasang"
                      type="text"
                      inputMode="numeric"
                      value={formatNumber(formData.stock)}
                      onChange={(e) => {
                        if (isEditing) return;
                        setFormData({ ...formData, stock: parseNumber(e.target.value) });
                      }}
                      className={`placeholder:text-muted-foreground ${isEditing ? 'bg-gray-100 text-gray-500 cursor-not-allowed' : ''}`}
                      placeholder="0"
                      readOnly={isEditing}
                    />
                    <p className="text-xs text-muted-foreground mt-1">Satuan: Pasang</p>
                  </div>
                ) : (
                  /* BOX brand: Box + Pcs inputs */
                  <>
                    <div className="flex gap-2">
                      <div className="flex-1">
                        <Label htmlFor="stock_box" className="text-xs text-muted-foreground">Box</Label>
                        <div className="relative">
                            <Input
                                id="stock_box"
                                type="text"
                                inputMode="numeric"
                                value={formatNumber(Math.floor((formData.stock || 0) / (pcsPerBox || 1)))}
                                onChange={(e) => {
                                    if (isEditing) return;
                                    const b = parseNumber(e.target.value);
                                    const p = (formData.stock || 0) % (pcsPerBox || 1);
                                    setFormData({ ...formData, stock: (b * (pcsPerBox || 1)) + p });
                                }}
                                className={`placeholder:text-muted-foreground ${isEditing ? 'bg-gray-100 text-gray-500 cursor-not-allowed' : ''}`}
                                placeholder="0"
                                readOnly={isEditing}
                            />
                            {pcsPerBox > 1 && (
                                <div className="absolute right-3 top-2.5 text-xs text-muted-foreground">
                                    x{pcsPerBox}
                                </div>
                            )}
                        </div>
                      </div>
                      <div className="flex-1">
                        <Label htmlFor="stock_pcs" className="text-xs text-muted-foreground">Pcs (Sisa)</Label>
                        <Input
                            id="stock_pcs"
                            type="text"
                            inputMode="numeric"
                            value={formatNumber((formData.stock || 0) % (pcsPerBox || 1))}
                            onChange={(e) => {
                                if (isEditing) return;
                                const p = parseNumber(e.target.value);
                                const b = Math.floor((formData.stock || 0) / (pcsPerBox || 1));
                                setFormData({ ...formData, stock: (b * (pcsPerBox || 1)) + p });
                            }}
                            className={`placeholder:text-muted-foreground ${isEditing ? 'bg-gray-100 text-gray-500 cursor-not-allowed' : ''}`}
                            placeholder="0"
                            readOnly={isEditing}
                        />
                      </div>
                    </div>
                    {pcsPerBox > 1 && (
                      <p className="text-xs text-muted-foreground mt-1">
                          Total: {formatNumber(formData.stock)} Pcs
                      </p>
                    )}
                  </>
                )}
                {isEditing && (
                    <p className="text-xs text-amber-600 mt-1">
                        Ubah stok melalui menu Stok Masuk/Keluar
                    </p>
                )}
              </div>
            </div>

            {!isEditing && (
              <Button type="button" variant="outline" onClick={addToList}>Tambah ke Daftar</Button>
            )}
            {queued.length > 0 && (
              <table className="w-full text-sm">
                <caption className="mb-2 text-left font-semibold">Daftar produk ({queued.length})</caption>
                <thead><tr className="border-b text-left"><th>Produk</th><th>Stok awal</th><th /></tr></thead>
                <tbody>{queued.map(({ input, sizes: lines }, index) => (
                  <tr key={index} className="border-b">
                    <td>{input.name}</td>
                    <td>{lines
                      ? lines.map(line => `Uk. ${line.size}: ${line.qty} pasang`).join(', ')
                      : `${formatNumber(input.stock)} pcs`}</td>
                    <td><Button type="button" variant="ghost" aria-label={`Hapus ${input.name} dari daftar`}
                      onClick={() => setQueued(items => items.filter((_, i) => i !== index))}>Hapus</Button></td>
                  </tr>
                ))}</tbody>
              </table>
            )}
            <div className="flex justify-end gap-2 pt-4">
              {isEditing && (
                <Button type="button" variant="destructive" onClick={onDelete}>
                  <Trash2 className="mr-2 h-4 w-4" />
                  Hapus
                </Button>
              )}
              <Button type="button" variant="outline" onClick={onClose}>
                Batal
              </Button>
              <Button type="submit" disabled={isLoading || checking} variant="outline">
                {isEditing ? (
                  <>
                    <Edit className="mr-2 h-4 w-4" />
                    Update
                  </>
                ) : (
                  <>
                    <Plus className="mr-2 h-4 w-4" />
                    {queued.length ? 'Simpan Semua' : 'Simpan'}
                  </>
                )}
              </Button>
            </div>
            </fieldset>
          </form>
        </CardContent>
      </Card>
    </div>
  );
}
