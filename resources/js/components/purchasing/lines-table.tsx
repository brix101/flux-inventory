import { http } from '@inertiajs/react';
import { ArrowDownIcon, ArrowUpIcon, MoreHorizontalIcon, PlusIcon, Trash2Icon } from 'lucide-react';
import { useEffect, useId, useState } from 'react';

import { DecimalInput } from '@/components/fields/decimal-input';
import { MoneyInput } from '@/components/fields/money-input';
import { RecordPicker } from '@/components/fields/record-picker';
import { Button } from '@/components/ui/button';
import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { Spinner } from '@/components/ui/spinner';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { formatMoney } from '@/lib/money';
import { productOption } from '@/lib/product-label';
import { emptyLine, isBelowMinimum, moveLine, previewPayload, type LineDraft } from '@/lib/purchase-lines';
import { formatQuantity } from '@/lib/quantity';
import { cn } from '@/lib/utils';
import type { PoLineDefaults, PoTotalsPreview, PoUnit } from '@/types/purchasing';

const PREVIEW_DEBOUNCE_MS = 400;

interface Props {
    lines: LineDraft[];
    /** Takes an update of the lines, applied to the lines as they are when it runs. */
    onChange: (update: (lines: LineDraft[]) => LineDraft[]) => void;
    units: PoUnit[];
    /** The product search (`/alpha/products/search`): active products not hidden here. */
    productSearchUrl: string;
    /** What a picked product fills in (unit, code, price), or `null` when it can't be asked. */
    fillIn: (productId: number) => Promise<PoLineDefaults | null>;
    editable: boolean;
    /**
     * Locked while saving: the rows stay as they are (no jump, focus kept); native inputs follow the
     * surrounding disabled fieldset, the Base UI pickers and buttons take it here.
     */
    disabled?: boolean;
    /** Why lines can't be added yet ("Pick the supplier first"), when they can't. */
    addBlockedBy?: string | null;
    currency: string;
    /** Each line's total from the server, by index; `null` while unknown. */
    lineTotals: (string | null)[];
    /** The document's total from the server: `amount` is `null` while unknown. */
    total: { amount: string | null; stale: boolean; failed: boolean };
    /** The form's errors, keyed `lines.0.quantity`. */
    errors: Partial<Record<string, string>>;
    /** The most lines allowed. */
    maxLines: number;
    /**
     * Each saved line's received quantity by its id, in the line's unit, once the PO is approved: a
     * Received column beside Quantity (read-only lines only). Leave it out before approval.
     */
    received?: Record<number, string> | null;
}

/**
 * The lines of a purchase document: product, the supplier's code, quantity, unit, unit price and the line
 * total the server calculated, with the document's total below them. Lines can be added, removed and
 * moved. It sends no totals and adds nothing up: the totals come from the server's preview.
 *
 * It sits flat in a record card and runs to the card's edges: the first and last columns take the
 * card's padding (`--card-spacing`), so they line up with the fields above.
 */
export function LinesTable({
    lines,
    onChange,
    units,
    productSearchUrl,
    fillIn,
    editable,
    disabled = false,
    addBlockedBy,
    currency,
    lineTotals,
    total,
    errors,
    maxLines,
    received = null,
}: Props) {
    const change = (key: string, patch: Partial<LineDraft>) =>
        onChange((current) => current.map((line) => (line.key === key ? { ...line, ...patch } : line)));

    const pickProduct = async (key: string, productId: number | null, label: string | null) => {
        if (productId === null) {
            change(key, { product: null, unitId: null, unitCategoryId: null, supplierCode: null, minQuantity: null });
            return;
        }
        const defaults = await fillIn(productId);
        if (!defaults) return;
        // By key: the line may have moved while the fill-in was on its way.
        onChange((current) =>
            current.map((line) =>
                line.key === key
                    ? {
                          ...line,
                          product: { value: productId, label: label ?? defaults.description },
                          unitId: defaults.unitId,
                          unitCategoryId: defaults.unitCategoryId,
                          supplierCode: defaults.supplierCode,
                          unitPrice: defaults.unitPrice ?? line.unitPrice,
                          minQuantity: defaults.minQuantity,
                          minQuantityUnitId: defaults.minQuantity ? defaults.unitId : null,
                      }
                    : line,
            ),
        );
    };
    const canAdd = editable && !disabled && !addBlockedBy && lines.length < maxLines;

    const showReceived = received !== null && !editable;
    const columns = editable || showReceived ? 7 : 6;

    return (
        <div className="flex flex-col gap-2">
            {/* Product takes the spare width; the table scrolls sideways only below the columns' minimums. */}
            <Table
                className={cn(
                    'table-fixed [&_tr>*:first-child]:pl-(--card-spacing) [&_tr>*:last-child]:pr-(--card-spacing)',
                    editable ? 'min-w-[52rem]' : showReceived ? 'min-w-[50rem]' : 'min-w-[45rem]',
                )}
            >
                <TableHeader>
                    <TableRow className="hover:bg-transparent">
                        <TableHead>Product</TableHead>
                        <TableHead className="w-38">Supplier code</TableHead>
                        <TableHead className={cn('text-right', editable ? 'w-24' : 'w-20')}>Quantity</TableHead>
                        {showReceived && <TableHead className="w-20 text-right">Received</TableHead>}
                        <TableHead className={editable ? 'w-34' : 'w-28'}>Unit</TableHead>
                        <TableHead className={cn('text-right', editable ? 'w-32' : 'w-28')}>Unit price</TableHead>
                        <TableHead className={cn('text-right', editable ? 'w-28' : 'w-30')}>Total</TableHead>
                        {editable && <TableHead className="w-24" aria-label="Line actions" />}
                    </TableRow>
                </TableHeader>
                <TableBody>
                    {lines.length === 0 && (
                        <TableRow className="hover:bg-transparent">
                            <TableCell colSpan={columns} className="py-6 text-center text-muted-foreground">
                                {editable ? (addBlockedBy ?? 'No products yet. Add one below.') : 'No products'}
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
                            productSearchUrl={productSearchUrl}
                            editable={editable}
                            disabled={disabled}
                            currency={currency}
                            lineTotal={lineTotals[index] ?? null}
                            received={
                                showReceived ? ((line.id !== null ? received?.[line.id] : null) ?? null) : undefined
                            }
                            errors={errors}
                            onChange={(patch) => change(line.key, patch)}
                            onPickProduct={(productId, label) => void pickProduct(line.key, productId, label)}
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
                                        onClick={() => onChange((current) => [...current, emptyLine()])}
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
            {/* Outside the table, so it stays in view when the table scrolls sideways. */}
            <div className="flex items-center justify-end gap-6 border-t px-(--card-spacing) pt-2 font-medium">
                <span id="po-total-label">Total</span>
                <output
                    aria-labelledby="po-total-label"
                    aria-busy={total.stale || undefined}
                    className={cn(
                        'flex h-8 items-center gap-2 tabular-nums transition-opacity',
                        total.stale && 'opacity-60',
                    )}
                >
                    {total.stale && <Spinner aria-hidden="true" className="size-4 text-muted-foreground" />}
                    {total.amount === null ? '—' : formatMoney(total.amount, currency)}
                </output>
            </div>
            {(errors.lines || total.failed) && (
                <div className="flex flex-col gap-1 px-(--card-spacing) text-sm">
                    {errors.lines && (
                        <p className="text-destructive" role="alert">
                            {errors.lines}
                        </p>
                    )}
                    {total.failed && <p className="text-muted-foreground">Totals didn’t update. Save to see them</p>}
                </div>
            )}
        </div>
    );
}

function LineRow({
    line,
    index,
    count,
    units,
    productSearchUrl,
    editable,
    disabled,
    currency,
    lineTotal,
    received,
    errors,
    onChange,
    onPickProduct,
    onMove,
    onRemove,
}: {
    line: LineDraft;
    index: number;
    count: number;
    units: PoUnit[];
    productSearchUrl: string;
    editable: boolean;
    disabled: boolean;
    currency: string;
    lineTotal: string | null;
    /** The Received column's value; `undefined` when the column isn't shown. */
    received?: string | null;
    errors: Partial<Record<string, string>>;
    onChange: (patch: Partial<LineDraft>) => void;
    /** The picked product's id and its `[SKU] Name` label. */
    onPickProduct: (productId: number | null, label: string | null) => void;
    onMove: (step: -1 | 1) => void;
    onRemove: () => void;
}) {
    const error = (field: string) => errors[`lines.${index}.${field}`];
    const lineError = ['id', 'product_id', 'description', 'quantity', 'unit_id', 'unit_price']
        .map((field) => error(field))
        .find(Boolean);
    const unitChoices = units.filter((unit) => unit.unitCategoryId === line.unitCategoryId);
    const unitName = units.find((unit) => unit.id === line.unitId)?.name ?? '';
    const minimumUnit = units.find((unit) => unit.id === line.minQuantityUnitId)?.name ?? '';
    const belowMinimum = line.minQuantityUnitId === line.unitId && isBelowMinimum(line.quantity, line.minQuantity);
    const label = `line ${index + 1}`;

    // The supplier's own code for the product, from its supplier price (not the SKU): read-only.
    const supplierCode = line.supplierCode ? (
        <span className="block min-w-0 truncate" title={line.supplierCode}>
            {line.supplierCode}
        </span>
    ) : (
        <span className="text-muted-foreground">—</span>
    );
    const hints = (
        <>
            {belowMinimum && line.minQuantity && (
                <span className="text-xs text-muted-foreground">
                    Minimum {formatQuantity(line.minQuantity)} {minimumUnit}
                </span>
            )}
        </>
    );

    if (!editable) {
        return (
            <TableRow>
                <TableCell className="align-top whitespace-normal">
                    <div className="flex flex-col gap-0.5">
                        <span className="font-medium">{line.product?.label}</span>
                        {hints}
                    </div>
                </TableCell>
                <TableCell className="align-top">{supplierCode}</TableCell>
                <TableCell className="text-right align-top tabular-nums">{formatQuantity(line.quantity)}</TableCell>
                {received !== undefined && (
                    <TableCell
                        className={cn(
                            'text-right align-top tabular-nums',
                            (received === null || /^0(\.0*)?$/.test(received)) && 'text-muted-foreground',
                        )}
                    >
                        {received === null ? '—' : formatQuantity(received)}
                    </TableCell>
                )}
                <TableCell className="align-top">{unitName}</TableCell>
                <TableCell className="text-right align-top tabular-nums">
                    {formatMoney(line.unitPrice, currency, 4)}
                </TableCell>
                <TableCell className="text-right align-top tabular-nums">
                    {lineTotal === null ? '—' : formatMoney(lineTotal, currency)}
                </TableCell>
            </TableRow>
        );
    }

    return (
        <>
            <TableRow className={cn(lineError && 'border-b-0')}>
                <TableCell className="align-top">
                    <div className="flex flex-col gap-1">
                        <RecordPicker
                            searchUrl={productSearchUrl}
                            selectedOption={line.product}
                            value={line.product?.value ?? null}
                            toOption={productOption}
                            onChange={(productId, option) => onPickProduct(productId, option?.label ?? null)}
                            placeholder="Search products"
                            aria-label={`Product, ${label}`}
                            disabled={disabled}
                            invalid={!!error('product_id')}
                        />
                        {hints}
                    </div>
                </TableCell>
                <TableCell className="align-top">
                    <span className="flex h-8 items-center">{supplierCode}</span>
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
                <TableCell className="align-top">
                    <MoneyInput
                        scale={4}
                        currency={currency}
                        value={line.unitPrice}
                        onChange={(unitPrice) => onChange({ unitPrice })}
                        aria-label={`Unit price, ${label}`}
                        aria-invalid={!!error('unit_price') || undefined}
                    />
                </TableCell>
                <TableCell className="h-8 text-right align-top tabular-nums">
                    <output className="flex h-8 items-center justify-end" aria-label={`Total, ${label}`}>
                        {lineTotal === null ? '—' : formatMoney(lineTotal, currency)}
                    </output>
                </TableCell>
                <TableCell className="align-top">
                    <div className="flex justify-end gap-1">
                        <LineMenu
                            label={label}
                            disabled={disabled}
                            first={index === 0}
                            last={index === count - 1}
                            onMove={onMove}
                        />
                        <LineAction hint="Remove" label={`Remove ${label}`} disabled={disabled} onClick={onRemove}>
                            <Trash2Icon />
                        </LineAction>
                    </div>
                </TableCell>
            </TableRow>
            {lineError && (
                <TableRow className="hover:bg-transparent">
                    <TableCell colSpan={7} className="pt-0 whitespace-normal text-sm text-destructive" role="alert">
                        {lineError}
                    </TableCell>
                </TableRow>
            )}
        </>
    );
}

/**
 * A line's icon button with a tooltip. It stays focusable and hoverable when disabled
 * (`focusableWhenDisabled` sets `aria-disabled` instead of `disabled`), so the hint can say why.
 */
function LineAction({
    hint,
    label,
    disabled,
    onClick,
    children,
}: {
    hint: string;
    label: string;
    disabled: boolean;
    onClick: () => void;
    children: React.ReactNode;
}) {
    return (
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
                        onClick={onClick}
                        aria-label={label}
                    />
                }
            >
                {children}
            </TooltipTrigger>
            <TooltipContent>{hint}</TooltipContent>
        </Tooltip>
    );
}

/**
 * A line's "⋯" menu: Move up and Move down, each disabled with its reason at either end (as
 * `RecordMenu` shows disabled items). Moves are rare, so they don't take room on every row.
 */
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
            <DropdownMenuContent
                align="end"
                className="w-auto min-w-40"
                // Inside a portal, clicks still bubble through React to the row.
                onClick={(event) => event.stopPropagation()}
            >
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

interface Preview {
    key: string;
    totals: PoTotalsPreview | null;
    failed: boolean;
}

/**
 * The server's totals for the lines as they stand (`POST {url}`), asked 400 ms after the last change
 * and cancelled when they change again. While the lines equal `saved.lines` it returns the saved
 * totals without asking. `stale` is true while an answer for the current lines is on its way.
 */
export function useTotalsPreview(
    url: string,
    lines: readonly LineDraft[],
    enabled: boolean,
    saved: { lines: readonly LineDraft[]; totals: PoTotalsPreview },
) {
    const payload = previewPayload(lines);
    const key = JSON.stringify(payload);
    const savedKey = JSON.stringify(previewPayload(saved.lines));
    const [answer, setAnswer] = useState<Preview | null>(null);
    const asks = enabled && key !== savedKey;

    useEffect(() => {
        if (!asks) return;
        const controller = new AbortController();
        const timer = window.setTimeout(async () => {
            try {
                const response = await http.getClient().request({
                    method: 'post',
                    url,
                    data: JSON.parse(key) as unknown,
                    headers: { Accept: 'application/json' },
                    signal: controller.signal,
                });
                setAnswer({ key, totals: JSON.parse(response.data) as PoTotalsPreview, failed: false });
            } catch {
                if (!controller.signal.aborted) setAnswer({ key, totals: null, failed: true });
            }
        }, PREVIEW_DEBOUNCE_MS);
        return () => {
            window.clearTimeout(timer);
            controller.abort();
        };
    }, [asks, key, url]);

    if (!asks) return { totals: saved.totals, stale: false, failed: false };
    if (answer?.key === key) return { totals: answer.totals, stale: false, failed: answer.failed };
    return { totals: answer?.totals ?? null, stale: true, failed: false };
}
