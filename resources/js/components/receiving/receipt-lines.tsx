import { QuantityInput } from '@/components/fields/quantity-input';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { formatQuantity } from '@/lib/quantity';
import { isFull, isOverCap, type ReceiveQuantities } from '@/lib/receipt-lines';
import { cn } from '@/lib/utils';
import type { ReceiveLine } from '@/types/receiving';

interface Props {
    lines: ReceiveLine[];
    quantities: ReceiveQuantities;
    onChange: (id: number, quantity: string) => void;
    /** Locked while receiving: native inputs follow the surrounding disabled fieldset. */
    disabled?: boolean;
    /** The form's errors, keyed `lines.0.quantity` by the line's row. */
    errors: Partial<Record<string, string>>;
}

/**
 * The Receive page's lines: the product, ordered, received, remaining and unit, read-only, and "Receive now" to type.
 * Each line shows the most it may still take (the company's tolerance included). It sits flat in the record card and
 * runs to its edges, like the PO's lines.
 */
export function ReceiptLines({ lines, quantities, onChange, disabled = false, errors }: Props) {
    return (
        <Table className="min-w-[44rem] table-fixed [&_tr>*:first-child]:pl-(--card-spacing) [&_tr>*:last-child]:pr-(--card-spacing)">
            <TableHeader>
                <TableRow className="hover:bg-transparent">
                    <TableHead>Product</TableHead>
                    <TableHead className="w-24 text-right">Ordered</TableHead>
                    <TableHead className="w-24 text-right">Received</TableHead>
                    <TableHead className="w-24 text-right">Remaining</TableHead>
                    <TableHead className="w-28">Unit</TableHead>
                    <TableHead className="w-40 text-right">Receive now</TableHead>
                </TableRow>
            </TableHeader>
            <TableBody>
                {lines.length === 0 && (
                    <TableRow className="hover:bg-transparent">
                        <TableCell colSpan={6} className="py-6 text-center text-muted-foreground">
                            No products
                        </TableCell>
                    </TableRow>
                )}
                {lines.map((line, index) => (
                    <LineRow
                        key={line.id}
                        line={line}
                        quantity={quantities[line.id] ?? ''}
                        error={errors[`lines.${index}.quantity`]}
                        disabled={disabled}
                        onChange={(quantity) => onChange(line.id, quantity)}
                    />
                ))}
            </TableBody>
        </Table>
    );
}

function LineRow({
    line,
    quantity,
    error,
    disabled,
    onChange,
}: {
    line: ReceiveLine;
    quantity: string;
    error?: string;
    disabled: boolean;
    onChange: (quantity: string) => void;
}) {
    const full = isFull(line);
    const over = isOverCap(line, quantity);
    const hintId = `receive-hint-${line.id}`;

    return (
        <>
            <TableRow className={cn(error && 'border-b-0')}>
                <TableCell className="align-top whitespace-normal">
                    <div className="flex min-h-8 flex-col justify-center gap-0.5">
                        <span className="font-medium">{line.product}</span>
                        {line.isService && <span className="text-xs text-muted-foreground">Service: no stock</span>}
                    </div>
                </TableCell>
                <QuantityCell value={line.ordered} />
                <QuantityCell value={line.received} />
                <QuantityCell value={line.remaining} />
                <TableCell className="align-top">
                    <span className="flex h-8 items-center">{line.unitName}</span>
                </TableCell>
                <TableCell className="align-top">
                    <div className="flex flex-col items-end gap-1">
                        <QuantityInput
                            value={quantity}
                            onChange={onChange}
                            disabled={disabled || full}
                            aria-label={`Receive now, ${line.product}`}
                            aria-invalid={!!error || over || undefined}
                            aria-describedby={hintId}
                        />
                        <span
                            id={hintId}
                            title={`At most ${formatQuantity(line.maximum)} ${line.unitName} in all`}
                            className={cn('text-xs tabular-nums', over ? 'text-destructive' : 'text-muted-foreground')}
                        >
                            {full ? 'Received in full' : `Up to ${formatQuantity(line.receivable)} ${line.unitName}`}
                        </span>
                    </div>
                </TableCell>
            </TableRow>
            {error && (
                <TableRow className="hover:bg-transparent">
                    <TableCell colSpan={6} className="pt-0 text-sm whitespace-normal text-destructive" role="alert">
                        {error}
                    </TableCell>
                </TableRow>
            )}
        </>
    );
}

function QuantityCell({ value }: { value: string }) {
    return (
        <TableCell className="align-top">
            <span className="flex h-8 items-center justify-end tabular-nums">{formatQuantity(value)}</span>
        </TableCell>
    );
}
