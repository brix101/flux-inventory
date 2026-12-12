import { Link } from '@inertiajs/react';

import { RecordHeader } from '@/components/record/record-header';
import { RecordPager, useBackToList } from '@/components/record/record-pager';
import { RECORD_CARD, RecordPage } from '@/components/record/record-page';
import { Card, CardContent } from '@/components/ui/card';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { AppLayout } from '@/layouts/app-layout';
import { formatDateTime } from '@/lib/history';
import { formatQuantity } from '@/lib/quantity';
import { cn } from '@/lib/utils';
import type { Company } from '@/types';
import type { ReceiptPageReceipt } from '@/types/receiving';

interface Props {
    company: Company;
    receipt: ReceiptPageReceipt;
}

/**
 * A receipt, read-only: receipts are never edited or deleted. No History aside: the receipt itself isn't audited (its
 * `po.received` entry is on the PO, its moves' entries on the products).
 */
export default function ReceiptShow({ company, receipt }: Props) {
    const base = `/${company.code}/receipts`;
    const listHref = useBackToList(base);
    const orderHref = `/${company.code}/purchase-orders/${receipt.purchaseOrder.id}`;
    const facts: { label: string; value: React.ReactNode; empty?: boolean }[] = [
        {
            label: 'Purchase order',
            value: (
                <Link href={orderHref} className="underline-offset-4 hover:underline">
                    {receipt.purchaseOrder.number}
                </Link>
            ),
        },
        { label: 'Supplier', value: receipt.supplier },
        { label: 'Location', value: receipt.location },
        { label: 'Received at', value: formatDateTime(receipt.receivedAt, company.timezone) },
        { label: 'Received by', value: receipt.receivedBy ?? 'Removed user' },
        {
            label: 'Supplier’s reference',
            value: receipt.supplierReference ?? 'None',
            empty: !receipt.supplierReference,
        },
    ];

    return (
        <AppLayout title={receipt.number} breadcrumbs={[{ label: receipt.number }]} listHref={listHref}>
            <RecordPage
                header={
                    <RecordHeader
                        title={receipt.number}
                        description={receipt.supplier}
                        pager={<RecordPager path={base} />}
                    />
                }
            >
                <Card className={RECORD_CARD}>
                    <CardContent className="flex flex-col gap-4">
                        <dl className="grid max-w-3xl grid-cols-[max-content_minmax(0,1fr)] gap-x-6 gap-y-2 text-sm">
                            {facts.map((fact) => (
                                <div key={fact.label} className="contents">
                                    <dt className="text-muted-foreground">{fact.label}</dt>
                                    <dd className={cn('tabular-nums', fact.empty && 'text-muted-foreground')}>
                                        {fact.value}
                                    </dd>
                                </div>
                            ))}
                        </dl>
                        {receipt.notes && (
                            <div className="flex max-w-3xl flex-col gap-1 text-sm">
                                <span className="text-muted-foreground" id="receipt-notes-label">
                                    Notes
                                </span>
                                <p className="whitespace-pre-line" aria-labelledby="receipt-notes-label">
                                    {receipt.notes}
                                </p>
                            </div>
                        )}
                    </CardContent>
                    <Table className="min-w-[36rem] table-fixed [&_tr>*:first-child]:pl-(--card-spacing) [&_tr>*:last-child]:pr-(--card-spacing)">
                        <TableHeader>
                            <TableRow className="hover:bg-transparent">
                                <TableHead>Product</TableHead>
                                <TableHead className="w-28 text-right">Quantity</TableHead>
                                <TableHead className="w-32">Unit</TableHead>
                                <TableHead className="w-40 text-right">In stock</TableHead>
                            </TableRow>
                        </TableHeader>
                        <TableBody>
                            {receipt.lines.map((line) => (
                                <TableRow key={line.id}>
                                    <TableCell className="whitespace-normal">
                                        <span className="font-medium">{line.product}</span>
                                    </TableCell>
                                    <TableCell className="text-right tabular-nums">
                                        {formatQuantity(line.quantity)}
                                    </TableCell>
                                    <TableCell>{line.unitName}</TableCell>
                                    <TableCell className="text-right tabular-nums">
                                        {line.stockQuantity === null ? (
                                            <span className="text-muted-foreground">Service: no stock</span>
                                        ) : (
                                            `= ${formatQuantity(line.stockQuantity)} ${line.stockUnitName ?? ''}`
                                        )}
                                    </TableCell>
                                </TableRow>
                            ))}
                        </TableBody>
                    </Table>
                </Card>
            </RecordPage>
        </AppLayout>
    );
}
