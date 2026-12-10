import { invoke } from '@tauri-apps/api/core';
import type { Product, CreateProductInput, UpdateProductInput } from '@/types/database';
import { readData, writeInventory, type Filter } from './db';

import { trackStockWrite } from './stockWrites';

export type ProductEntry = { input: Omit<CreateProductInput, 'transaction_date' | 'note'>; sizes?: SizeLine[] };

export type SizeValues = Record<string, string>;
export function sizeLines(values: SizeValues) {
  const lines = Object.entries(values).filter(([,v]) => v !== '').map(([size,v]) => {
    const qty = Number(v);
    if (!/^\d+$/.test(v) || !Number.isSafeInteger(qty)) throw new Error(`Jumlah ukuran ${size} harus bilangan bulat.`);
    return { size, qty };
  });
  if (!lines.length) throw new Error('Isi jumlah untuk minimal satu ukuran.');
  return lines;
}
export type SizeLine = { size: string; qty: number };
export function variants(model: Product): Product[] {
  if (!model.variants_json) return [];
  const rows: Partial<Product>[] = JSON.parse(model.variants_json);
  return rows.map(row => ({ ...model, ...row, variants_json: null })).sort((a,b) => (a.size ?? '').localeCompare(b.size ?? '', 'id', {numeric:true}));
}
export const ProductRepo = {
  checkEntry: (entry: ProductEntry) => invoke<void>('check_product_entry', { entry }),
  createBatch: trackStockWrite((entries: ProductEntry[], day: string, note: string) =>
    invoke<void>('product_batch', { entries, day, note })),
  models: (keyword: string) => readData<Product>('models', { keyword, limit: 100 }),
  sizeBatch: (action: 'create' | 'IN' | 'OUT', input: Partial<CreateProductInput> & { created_at?: string }, lines: SizeLine[]) =>
    invoke<void>('size_batch', {action, input, lines}),
  list: (filter: Filter) => readData<Product>('products', filter),
  getAllProducts: (limit?: number) => readData<Product>('products', { limit }),
  searchProducts: (keyword: string) => readData<Product>('products', { keyword, limit: 100 }),
  async getProductById(id: number) { return (await readData<Product>('product', { id }))[0] ?? null; },
  createProduct: (input: CreateProductInput) => writeInventory<Product>('create_product', input),
  updateProduct: (input: UpdateProductInput) => writeInventory<Product>('update_product', input),
  deleteProduct: (id: number) => writeInventory<boolean>('delete_product', { id }),
  getLowStockProducts: (limit?: number) => readData<Product>('low_stock', { limit }),
  async getStats() { return (await readData<{ count: number; total: number; low_count: number }>('product_stats'))[0]; },
  async getProductCount() { return (await readData<{ count: number }>('product_stats'))[0].count; },
  async getTotalStock() { return (await readData<{ total: number }>('product_stats'))[0].total; },
  async getStockByBrand(brand: string) {
    const [data] = await readData<{ totalStock: number; pcsPerBox: number; calculationType: 'BOX'|'SIZE' }>('brand_stock', { brand });
    if (!data) throw new Error('Merek tidak ditemukan.');
    return data;
  },
};
