import { Deferred, router } from '@inertiajs/react';
import { PencilIcon, PlusIcon, Trash2Icon } from 'lucide-react';
import { useState } from 'react';

import { useConfirm } from '@/components/confirm-dialog';
import { SupplierPriceDialog } from '@/components/products/supplier-price-dialog';
import { Button } from '@/components/ui/button';
import { Skeleton } from '@/components/ui/skeleton';
import { formatMoney } from '@/lib/money';
import { formatQuantity } from '@/lib/quantity';
import { leadTimeText, usedByText } from '@/lib/supplier-prices';
import type { Company } from '@/types';
import type { ProductDetail, UnitOption } from '@/types/catalog';
import type { SupplierPriceRow } from '@/types/purchasing';

interface Props {
    company: Company;
    product: ProductDetail;
    units: UnitOption[];
    /** Deferred; left out without `suppliers:view` (then the tab isn't shown). */
    prices?: SupplierPriceRow[];
    /** `suppliers:edit` here. */
    editable: boolean;
    /** Super admins only. */
    changeOwner: boolean;
    /** The page's Save is running: Add, Edit and Remove wait for it. */
    locked: boolean;
}

/** `null` closed, `'new'` adding, else the row being edited. */
type Editing = null | 'new' | SupplierPriceRow;

/**
 * The product's supplier prices, shared by every company. Add, Edit and Remove each save on their
 * own, apart from the page's Save.
 */
export function SupplierPricesTab({ company, product, units, prices, editable, changeOwner, locked }: Props) {
    const confirm = useConfirm();
    const [editing, setEditing] = useState<Editing>(null);
    const stockUnit = units.find((unit) => unit.id === product.stockUnitId);
    const choices = units.filter((unit) => unit.unitCategoryId === stockUnit?.unitCategoryId);

    const remove = async (row: SupplierPriceRow) => {
        const confirmed = await confirm({
            title: `Remove the ${row.supplier.name} price?`,
            description: `${row.usedBy.length > 0 ? `${usedByText(row.usedBy)} ` : ''}It's removed for every company; purchase orders keep their lines.`,
            confirmLabel: 'Remove',
            destructive: true,
        });
        if (!confirmed) return;
        router.delete(`/${company.code}/products/${product.id}/supplier-prices/${row.id}`, {
            async: true,
            preserveScroll: true,
            only: ['supplierPrices', 'history', 'status'],
        });
    };

    return (
        <div className="flex flex-col gap-4">
            <div className="flex flex-wrap items-start justify-between gap-4">
                <p className="max-w-prose text-sm text-muted-foreground">
                    Shared by every company. A new purchase order line takes its unit and code from here, and its price
                    when the currency is {company.currency}.
                </p>
                {editable && (
                    <Button type="button" variant="outline" disabled={locked} onClick={() => setEditing('new')}>
                        <PlusIcon data-icon="inline-start" />
                        Add
                    </Button>
                )}
            </div>
            <Deferred data="supplierPrices" fallback={<Loading />} rescue={<Failed />}>
                <Rows
                    rows={prices ?? []}
                    currency={company.currency}
                    editable={editable}
                    locked={locked}
                    onEdit={setEditing}
                    onRemove={(row) => void remove(row)}
                />
            </Deferred>
            {editing !== null && (
                <SupplierPriceDialog
                    company={company}
                    product={product}
                    units={choices}
                    row={editing === 'new' ? null : editing}
                    changeOwner={changeOwner}
                    onClose={() => setEditing(null)}
                />
            )}
        </div>
    );
}

interface RowsProps {
    rows: SupplierPriceRow[];
    /** The company's currency: other currencies are named after the price. */
    currency: string;
    editable: boolean;
    locked: boolean;
    onEdit: (row: SupplierPriceRow) => void;
    onRemove: (row: SupplierPriceRow) => void;
}

function Rows({ rows, currency, editable, locked, onEdit, onRemove }: RowsProps) {
    if (rows.length === 0) {
        return (
            <p className="rounded-lg border border-dashed px-4 py-6 text-center text-sm text-muted-foreground">
                No supplier prices yet
            </p>
        );
    }

    return (
        <ul className="divide-y rounded-lg border" aria-label="Supplier prices">
            {rows.map((row) => (
                <li key={row.id} className="flex items-start gap-3 px-4 py-3">
                    <div className="grid min-w-0 flex-1 gap-1 sm:grid-cols-[1fr_auto] sm:gap-x-4">
                        <span className="truncate font-medium">{row.supplier.name}</span>
                        <span className="text-sm tabular-nums sm:text-right">
                            {formatMoney(row.price, row.currency, 4)}
                            {/* Another currency's symbol can be ambiguous ($): name it. */}
                            {row.currency !== currency && (
                                <span className="ml-1 text-muted-foreground">{row.currency}</span>
                            )}
                            <span className="text-muted-foreground"> per {row.unitName}</span>
                        </span>
                        <span className="text-sm text-muted-foreground sm:col-span-2">{details(row)}</span>
                    </div>
                    {editable && (
                        <div className="flex shrink-0 gap-1">
                            <Button
                                type="button"
                                variant="ghost"
                                size="icon-sm"
                                disabled={locked}
                                onClick={() => onEdit(row)}
                                aria-label={`Edit the ${row.supplier.name} price in ${row.currency}`}
                            >
                                <PencilIcon />
                            </Button>
                            <Button
                                type="button"
                                variant="ghost"
                                size="icon-sm"
                                disabled={locked}
                                onClick={() => onRemove(row)}
                                aria-label={`Remove the ${row.supplier.name} price in ${row.currency}`}
                            >
                                <Trash2Icon />
                            </Button>
                        </div>
                    )}
                </li>
            ))}
        </ul>
    );
}

/** "Code MF-M8 · Minimum 500 · 5 days lead time · Owned by Alpha Trading", leaving out what's empty. */
function details(row: SupplierPriceRow) {
    return [
        row.supplierCode && `Code ${row.supplierCode}`,
        row.minQuantity !== null && `Minimum ${formatQuantity(row.minQuantity)} ${row.unitName}`,
        row.leadTimeDays !== null && `${leadTimeText(row.leadTimeDays)} lead time`,
        `Owned by ${row.ownerCompany.name}`,
    ]
        .filter(Boolean)
        .join(' · ');
}

function Loading() {
    return (
        <div className="flex flex-col gap-2" aria-busy="true">
            <span className="sr-only">Loading supplier prices</span>
            <Skeleton className="h-8 w-full" />
            <Skeleton className="h-8 w-full" />
        </div>
    );
}

function Failed() {
    return (
        <p className="text-sm text-destructive">Supplier prices couldn't be loaded. Reload the page to try again.</p>
    );
}
