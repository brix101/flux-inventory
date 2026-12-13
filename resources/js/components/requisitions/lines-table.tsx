import { ArrowDownIcon, ArrowUpIcon, MoreHorizontalIcon, PlusIcon, Trash2Icon } from 'lucide-react';
import { Link } from '@inertiajs/react';
import { useId } from 'react';

import { DecimalInput } from '@/components/fields/decimal-input';
import { RecordPicker } from '@/components/fields/record-picker';
import { Button } from '@/components/ui/button';
import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Input } from '@/components/ui/input';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { productLabel } from '@/lib/product-label';
import { formatQuantity } from '@/lib/quantity';
import type { RecordOption } from '@/lib/record-search';
import { moveLine } from '@/lib/purchase-lines';
import { emptyRequisitionLine, lineColumnWidths, type RequisitionLineDraft } from '@/lib/requisition-lines';
import { cn } from '@/lib/utils';
import type { PoUnit } from '@/types/purchasing';
import type { StockProduct } from '@/types/stock';

/** The result as "[SKU] Name", keeping the units the line fills in from. */
function stockedOption(option: RecordOption): RecordOption {
    return { ...option, label: productLabel(option.label, option.description) };
}

interface Props {
    lines: RequisitionLineDraft[];
    /** Takes an update of the lines, applied to the lines as they are when it runs. */
    onChange: (update: (lines: RequisitionLineDraft[]) => RequisitionLineDraft[]) => void;
    units: PoUnit[];
    companyCode: string;
    /** Every line field can change (a draft the user may edit, or a new requisition). */
    editable: boolean;
    /** Only each line's supplier can change (an approved requisition, for a fulfiller). */
    suppliersOnly: boolean;
    /** The viewer sees suppliers (`suppliers:view`): the Supplier column shows. */
    showSuppliers: boolean;
    /** Locked while saving; the Base UI pickers and buttons take it here. */
    disabled?: boolean;
    /** The form's errors, keyed `lines.0.quantity`. */
    errors: Partial<Record<string, string>>;
    maxLines: number;
}

/**
 * A requisition's lines: product, quantity, unit, supplier and note, with the PO each became once
 * ordered. No prices. Lines can be added, removed and moved while the requisition is a draft.
 *
 * It sits flat in a record card: the first and last columns take the card's padding.
 */
export function RequisitionLinesTable({
    lines,
    onChange,
    units,
    companyCode,
    editable,
    suppliersOnly,
    showSuppliers,
    disabled = false,
    errors,
    maxLines,
}: Props) {
    const change = (key: string, patch: Partial<RequisitionLineDraft>) =>
        onChange((current) => current.map((line) => (line.key === key ? { ...line, ...patch } : line)));
    const ordered = lines.some((line) => !!line.purchaseOrder);
    const widths = lineColumnWidths({ editable, showSuppliers, ordered });
    const width = (rem: number) => ({ width: `${rem}rem` });
    const columns = 3 + (showSuppliers ? 1 : 0) + 1 + (ordered ? 1 : 0) + (editable ? 1 : 0);
    const canAdd = editable && !disabled && lines.length < maxLines;

    return (
        <div className="flex flex-col gap-2">
            <Table
                className="table-fixed [&_tr>*:first-child]:pl-(--card-spacing) [&_tr>*:last-child]:pr-(--card-spacing)"
                style={{ minWidth: `${widths.table}rem` }}
            >
                <TableHeader>
                    <TableRow className="hover:bg-transparent">
                        <TableHead>Product</TableHead>
                        <TableHead className="text-right" style={width(widths.quantity)}>
                            Quantity
                        </TableHead>
                        <TableHead style={width(widths.unit)}>Unit</TableHead>
                        {widths.supplier !== null && <TableHead style={width(widths.supplier)}>Supplier</TableHead>}
                        <TableHead style={width(widths.note)}>Note</TableHead>
                        {widths.purchaseOrder !== null && (
                            <TableHead style={width(widths.purchaseOrder)}>Purchase order</TableHead>
                        )}
                        {widths.actions !== null && (
                            <TableHead style={width(widths.actions)} aria-label="Line actions" />
                        )}
                    </TableRow>
                </TableHeader>
                <TableBody>
                    {lines.length === 0 && (
                        <TableRow className="hover:bg-transparent">
                            <TableCell colSpan={columns} className="py-6 text-center text-muted-foreground">
                                {editable ? 'No products yet. Add one below.' : 'No products'}
                            </TableCell>
                        </TableRow>
                    )}
                    {lines.map((line, index) => (
                        <LineRow
                            key={line.key}
                            line={line}
                            index={index}
                            count={lines.length}
                            units={units}
                            companyCode={companyCode}
                            editable={editable}
                            supplierEditable={editable || suppliersOnly}
                            showSuppliers={showSuppliers}
                            ordered={ordered}
                            columns={columns}
                            disabled={disabled}
                            errors={errors}
                            onChange={(patch) => change(line.key, patch)}
                            onMove={(step) =>
                                onChange((current) =>
                                    moveLine(
                                        current,
                                        current.findIndex((row) => row.key === line.key),
                                        step,
                                    ),
                                )
                            }
                            onRemove={() => onChange((current) => current.filter((row) => row.key !== line.key))}
                        />
                    ))}
                    {editable && (
                        <TableRow className="hover:bg-transparent">
                            <TableCell colSpan={columns}>
                                <div className="flex flex-wrap items-center gap-3">
                                    <Button
                                        type="button"
                                        variant="outline"
                                        size="sm"
                                        disabled={!canAdd}
                                        onClick={() =>
                                            onChange((current) => [...current, emptyRequisitionLine(showSuppliers)])
                                        }
                                    >
                                        <PlusIcon data-icon="inline-start" />
                                        Add a product
                                    </Button>
                                    {lines.length >= maxLines && (
                                        <span className="text-sm text-muted-foreground">At most {maxLines} lines</span>
                                    )}
                                </div>
                            </TableCell>
                        </TableRow>
                    )}
                </TableBody>
            </Table>
            {errors.lines && (
                <p className="px-(--card-spacing) text-sm text-destructive" role="alert">
                    {errors.lines}
                </p>
            )}
        </div>
    );
}

function LineRow({
    line,
    index,
    count,
    units,
    companyCode,
    editable,
    supplierEditable,
    showSuppliers,
    ordered,
    columns,
    disabled,
    errors,
    onChange,
    onMove,
    onRemove,
}: {
    line: RequisitionLineDraft;
    index: number;
    count: number;
    units: PoUnit[];
    companyCode: string;
    editable: boolean;
    supplierEditable: boolean;
    showSuppliers: boolean;
    ordered: boolean;
    columns: number;
    disabled: boolean;
    errors: Partial<Record<string, string>>;
    onChange: (patch: Partial<RequisitionLineDraft>) => void;
    onMove: (step: -1 | 1) => void;
    onRemove: () => void;
}) {
    const error = (field: string) => errors[`lines.${index}.${field}`];
    const lineError = ['id', 'product_id', 'quantity', 'unit_id', 'supplier_id', 'note']
        .map((field) => error(field))
        .find(Boolean);
    const unitChoices = units.filter((unit) => unit.unitCategoryId === line.unitCategoryId);
    const unitName = units.find((unit) => unit.id === line.unitId)?.name ?? '';
    const label = `line ${index + 1}`;

    const pickProduct = (productId: number | null, option: RecordOption | null) => {
        if (productId === null || option === null) {
            onChange({ product: null, unitId: null, unitCategoryId: null });
            return;
        }
        // A `stocked=1` result carries its units.
        const stocked = option as Partial<StockProduct>;
        onChange({
            product: { value: productId, label: option.label },
            unitId: stocked.purchaseUnitId ?? null,
            unitCategoryId: stocked.unitCategoryId ?? null,
        });
    };

    const supplierCell = supplierEditable ? (
        <RecordPicker
            searchUrl={`/${companyCode}/contacts/search?role=supplier`}
            selectedOption={line.supplier ?? null}
            value={line.supplier?.value ?? null}
            onChange={(value, option) =>
                onChange({ supplier: value === null || option === null ? null : { value, label: option.label } })
            }
            placeholder="Search suppliers"
            aria-label={`Supplier, ${label}`}
            disabled={disabled}
            invalid={!!error('supplier_id')}
        />
    ) : line.supplier ? (
        <span className="block min-w-0 truncate" title={line.supplier.label}>
            {line.supplier.label}
        </span>
    ) : (
        <span className="text-muted-foreground">—</span>
    );
    const purchaseOrderCell = line.purchaseOrder ? (
        <Link
            href={`/${companyCode}/purchase-orders/${line.purchaseOrder.id}`}
            className="underline-offset-4 hover:underline"
        >
            {line.purchaseOrder.number}
        </Link>
    ) : (
        <span className="text-muted-foreground">—</span>
    );
    const errorRow = lineError && (
        <TableRow className="hover:bg-transparent">
            <TableCell colSpan={columns} className="pt-0 text-sm whitespace-normal text-destructive" role="alert">
                {lineError}
            </TableCell>
        </TableRow>
    );

    if (!editable) {
        return (
            <>
                <TableRow className={cn(lineError && 'border-b-0')}>
                    <TableCell className="align-top font-medium whitespace-normal">
                        <span className={cn(supplierEditable && 'flex h-8 items-center')}>{line.product?.label}</span>
                    </TableCell>
                    <TableCell className="text-right align-top tabular-nums">
                        <span className={cn(supplierEditable && 'flex h-8 items-center justify-end')}>
                            {formatQuantity(line.quantity)}
                        </span>
                    </TableCell>
                    <TableCell className="align-top">
                        <span className={cn(supplierEditable && 'flex h-8 items-center')}>{unitName}</span>
                    </TableCell>
                    {showSuppliers && <TableCell className="align-top">{supplierCell}</TableCell>}
                    <TableCell className="align-top whitespace-normal">
                        <span
                            className={cn(
                                supplierEditable && 'flex min-h-8 items-center',
                                !line.note && 'text-muted-foreground',
                            )}
                        >
                            {line.note || '—'}
                        </span>
                    </TableCell>
                    {ordered && <TableCell className="align-top">{purchaseOrderCell}</TableCell>}
                </TableRow>
                {errorRow}
            </>
        );
    }

    return (
        <>
            <TableRow className={cn(lineError && 'border-b-0')}>
                <TableCell className="align-top">
                    <RecordPicker
                        searchUrl={`/${companyCode}/products/search?stocked=1`}
                        selectedOption={line.product}
                        value={line.product?.value ?? null}
                        toOption={stockedOption}
                        onChange={pickProduct}
                        placeholder="Search products"
                        aria-label={`Product, ${label}`}
                        disabled={disabled}
                        invalid={!!error('product_id')}
                    />
                </TableCell>
                <TableCell className="align-top">
                    <DecimalInput
                        scale={3}
                        value={line.quantity}
                        onChange={(quantity) => onChange({ quantity })}
                        aria-label={`Quantity, ${label}`}
                        aria-invalid={!!error('quantity') || undefined}
                    />
                </TableCell>
                <TableCell className="align-top">
                    <NativeSelect
                        className="w-full"
                        value={line.unitId ?? ''}
                        onChange={(event) => onChange({ unitId: Number(event.target.value) })}
                        disabled={disabled || unitChoices.length === 0}
                        aria-label={`Unit, ${label}`}
                        aria-invalid={!!error('unit_id') || undefined}
                    >
                        {line.unitId === null && <NativeSelectOption value="">Unit</NativeSelectOption>}
                        {unitChoices.map((unit) => (
                            <NativeSelectOption key={unit.id} value={unit.id}>
                                {unit.name}
                            </NativeSelectOption>
                        ))}
                    </NativeSelect>
                </TableCell>
                {showSuppliers && <TableCell className="align-top">{supplierCell}</TableCell>}
                <TableCell className="align-top">
                    <Input
                        value={line.note}
                        onChange={(event) => onChange({ note: event.target.value })}
                        maxLength={200}
                        placeholder="Optional"
                        aria-label={`Note, ${label}`}
                        aria-invalid={!!error('note') || undefined}
                    />
                </TableCell>
                {ordered && <TableCell className="align-top">{purchaseOrderCell}</TableCell>}
                <TableCell className="align-top">
                    <div className="flex justify-end gap-1">
                        <LineMenu
                            label={label}
                            disabled={disabled}
                            first={index === 0}
                            last={index === count - 1}
                            onMove={onMove}
                        />
                        <Tooltip>
                            <TooltipTrigger
                                render={
                                    <Button
                                        type="button"
                                        variant="ghost"
                                        size="icon-sm"
                                        className="aria-disabled:opacity-50 aria-disabled:hover:bg-transparent"
                                        disabled={disabled}
                                        focusableWhenDisabled
                                        onClick={onRemove}
                                        aria-label={`Remove ${label}`}
                                    />
                                }
                            >
                                <Trash2Icon />
                            </TooltipTrigger>
                            <TooltipContent>Remove</TooltipContent>
                        </Tooltip>
                    </div>
                </TableCell>
            </TableRow>
            {errorRow}
        </>
    );
}

/** A line's "⋯" menu: Move up and Move down, each disabled with its reason at either end. */
function LineMenu({
    label,
    disabled,
    first,
    last,
    onMove,
}: {
    label: string;
    disabled: boolean;
    first: boolean;
    last: boolean;
    onMove: (step: -1 | 1) => void;
}) {
    const id = useId();
    const items = [
        { key: 'up', label: 'Move up', icon: ArrowUpIcon, step: -1 as const, hint: first ? 'Already first' : null },
        { key: 'down', label: 'Move down', icon: ArrowDownIcon, step: 1 as const, hint: last ? 'Already last' : null },
    ];

    return (
        <DropdownMenu>
            <DropdownMenuTrigger
                render={
                    <Button
                        type="button"
                        variant="ghost"
                        size="icon-sm"
                        aria-label={`More actions for ${label}`}
                        onClick={(event) => event.stopPropagation()}
                    />
                }
                disabled={disabled}
            >
                <MoreHorizontalIcon />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-auto min-w-40" onClick={(event) => event.stopPropagation()}>
                {items.map((item) => {
                    const Icon = item.icon;
                    const hintId = item.hint ? `${id}-${item.key}-hint` : undefined;
                    const faded = item.hint ? 'opacity-50' : undefined;
                    return (
                        <DropdownMenuItem
                            key={item.key}
                            disabled={!!item.hint}
                            aria-label={item.hint ? item.label : undefined}
                            aria-describedby={hintId}
                            className={item.hint ? 'items-start data-disabled:opacity-100' : undefined}
                            onClick={() => onMove(item.step)}
                        >
                            <Icon className={cn(item.hint && 'mt-0.5', faded)} />
                            <span className="flex flex-col">
                                <span className={faded}>{item.label}</span>
                                {item.hint && (
                                    <span id={hintId} className="text-xs text-muted-foreground">
                                        {item.hint}
                                    </span>
                                )}
                            </span>
                        </DropdownMenuItem>
                    );
                })}
            </DropdownMenuContent>
        </DropdownMenu>
    );
}
