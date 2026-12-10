import { ProductRepo, type ProductEntry } from '@/repositories/ProductRepo';
import { useRef, useState } from 'react';
import { useProductStore } from '@/stores';
import type { Product, CreateProductInput } from '@/types/database';
import { format } from 'date-fns';

export function useProductForm() {
    const {
        updateProduct,
        deleteProduct,
        setSelectedProduct,
        selectedProduct
    } = useProductStore();

    const [showModal, setShowModal] = useState(false);
    const [isEditing, setIsEditing] = useState(false);
    const [formData, setFormData] = useState<CreateProductInput>({
        name: '',
        brand: '',
        brand_type: '',
        type_number: '',
        color: '',
        size: '',
        stock: 0,
        min_stock: 5,
        transaction_date: format(new Date(), 'yyyy-MM-dd'),
        note: '',
    });

    const resetForm = () => {
        setFormData({
            name: '',
            brand: '',
            brand_type: '',
            type_number: '',
            color: '',
            size: '',
            stock: 0,
            min_stock: 5,
            transaction_date: format(new Date(), 'yyyy-MM-dd'),
            note: '',
        });
    };

    const handleAddNew = () => {
        setSelectedProduct(null);
        resetForm();
        setIsEditing(false);
        setShowModal(true);
    };

    const handleEdit = (product: Product) => {
        setSelectedProduct(product);
        setFormData({
            name: product.name,
            brand: product.brand || '',
            brand_type: product.brand_type || '',
            type_number: product.type_number || '',
            color: product.color || '',
            size: product.size || '',
            stock: product.stock,
            min_stock: product.min_stock,
            transaction_date: product.created_at ? product.created_at.split(' ')[0] : format(new Date(), 'yyyy-MM-dd'),
            note: undefined,
        });
        setIsEditing(true);
        setShowModal(true);
    };

    const batchPending = useRef(false);
    const [savingBatch, setSavingBatch] = useState(false);
    const handleSubmit = async (entries: ProductEntry[]) => {
        if (!isEditing) {
            if (batchPending.current) return;
            batchPending.current = true;
            setSavingBatch(true);
            try {
                await ProductRepo.createBatch(entries, formData.transaction_date || '', formData.note || '');
                useProductStore.setState(s => ({ revision: s.revision + 1 }));
                setShowModal(false);
            } catch (error) {
                alert(String(error));
            } finally {
                batchPending.current = false;
                setSavingBatch(false);
            }
            return;
        }
        if (isEditing && selectedProduct) {
            // When editing, exclude only stock (stock should only change via transactions)
            const editData = { ...formData, name: entries[0].input.name };
            delete editData.stock;
            if (editData.transaction_date === selectedProduct.created_at?.split(' ')[0]) delete editData.transaction_date;
            if (!await updateProduct({ id: selectedProduct.id, ...editData })) return;
        }

        setShowModal(false);
    };

    const handleDelete = async () => {
        if (selectedProduct && confirm('Yakin ingin menghapus produk ini?')) {
            await deleteProduct(selectedProduct.id);
            setShowModal(false);
            }
    };

    // Delete product by ID (for direct delete from table)
    const handleDeleteProduct = async (productId?: number) => {
        const idToDelete = productId ?? selectedProduct?.id;
        if (idToDelete) {
            await deleteProduct(idToDelete);
            setShowModal(false);
            }
    };

    return {
        showModal,
        savingBatch,
        setShowModal,
        isEditing,
        formData,
        setFormData,
        handleAddNew,
        handleEdit,
        handleSubmit,
        handleDelete,
        handleDeleteProduct
    };
}
