import { useState } from 'react';
import { Input } from '@/components/ui/input';
import { Button } from '@/components/ui/button';
import type { Product } from '@/types/database';

import type { SizeValues } from '@/repositories/ProductRepo';

export function SizeGrid({values, onChange, products = [], outgoing = false}: {
  values: SizeValues; onChange: (values: SizeValues) => void; products?: Product[]; outgoing?: boolean;
}) {
  const [extra, setExtra] = useState('');
  const sizes = [...new Set([...Array.from({length:9}, (_,i) => String(36+i)), ...products.map(p=>p.size || '').filter(Boolean), ...Object.keys(values)])]
    .sort((a,b)=>a.localeCompare(b,'id',{numeric:true}));
  return <fieldset className="space-y-2">
    <legend>Jumlah pasang per ukuran</legend>
    <div className="grid grid-cols-3 sm:grid-cols-5 gap-2">{sizes.map(size => <label key={size}>
      Ukuran {size}
      <Input inputMode="numeric" placeholder="-" value={Object.prototype.hasOwnProperty.call(values,size) ? values[size] : ''} onChange={e=>onChange({...values,[size]:e.target.value})}/>
      {outgoing && <small>Tersedia {products.find(p=>p.size===size)?.stock ?? 0}</small>}
    </label>)}</div>
    <div className="flex items-end gap-2"><label>Ukuran tambahan
      <Input value={extra} onChange={e=>setExtra(e.target.value)} placeholder="Misalnya 45"/>
    </label>
    <Button type="button" variant="outline" disabled={!extra.trim() || sizes.includes(extra.trim())} onClick={()=>{
      onChange({...values,[extra.trim()]:''});
      setExtra('');
    }}>Tambah ukuran</Button></div>
  </fieldset>;
}
