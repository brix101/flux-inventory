import type { HistoryEntry } from '@/types';

/** The most entries a record's history shows (`audit::HISTORY_LIMIT`). */
export const HISTORY_LIMIT = 200;

/** Labels for the audit log's event filter; the keys match `audit::EVENTS`. */
export const eventLabels: Record<string, string> = {
    created: 'Created',
    updated: 'Changed',
    deleted: 'Deleted',
    'attachment.deleted': 'Attachment deleted for good',
    'attachment.removed': 'Attachment removed',
    'data.exported': 'List exported',
    'group.changed': 'Group changed',
    'invitation.accepted': 'Invitation accepted',
    'invitation.sent': 'Invitation sent',
    'location.archived': 'Location archived',
    'location.restored': 'Location restored',
    'partner.archived': 'Contact archived',
    'partner.hidden': 'Contact hidden in this company',
    'partner.restored': 'Contact restored',
    'partner.shown': 'Contact shown in this company',
    'pricelist.archived': 'Pricelist archived',
    'pricelist.restored': 'Pricelist restored',
    'po.approval_requested': 'Approval requested',
    'po.approval_withdrawn': 'Approval request withdrawn',
    'po.approved': 'Approved',
    'po.cancelled': 'Cancelled',
    'po.closed': 'Closed',
    'po.received': 'Received',
    'po.refused': 'Refused',
    'po.reset_to_draft': 'Back to draft',
    'product.archived': 'Product archived',
    'product.hidden': 'Hidden in this company',
    'product.image_changed': 'Image changed',
    'product.image_failed': 'Image not processed',
    'product.image_removed': 'Image removed',
    'product.restored': 'Product restored',
    'product.shown': 'Shown in this company',
    'requisition.approval_requested': 'Approval requested',
    'requisition.approval_withdrawn': 'Approval request withdrawn',
    'requisition.approved': 'Approved',
    'requisition.cancelled': 'Cancelled',
    'requisition.ordered': 'Ordered',
    'requisition.refused': 'Refused',
    'requisition.reset_to_draft': 'Back to draft',
    'stock.adjusted': 'Stock adjusted',
    'stock.received': 'Stock received',
    'stock.transferred': 'Stock transferred',
    'user.access_changed': 'Access rights changed',
    'user.joined': 'Added to the company',
    'warehouse.archived': 'Warehouse archived',
    'warehouse.restored': 'Warehouse restored',
};

/** Labels for the audit log's record filter; the keys match `audit::RECORD_TYPES`. */
export const recordLabels: Record<string, string> = {
    attachment: 'Attachment',
    category: 'Category',
    company: 'Company',
    group: 'Group',
    invitation: 'Invitation',
    location: 'Location',
    partner: 'Contact',
    partner_settings: 'Contact settings',
    pricelist: 'Pricelist',
    pricelist_item: 'Pricelist rule',
    product: 'Product',
    product_settings: 'Product settings',
    purchase_order: 'Purchase order',
    purchase_order_line: 'Purchase order line',
    requisition: 'Requisition',
    requisition_line: 'Requisition line',
    stock_move: 'Stock move',
    supplier_price: 'Supplier price',
    tax: 'Tax',
    unit: 'Unit',
    user: 'User',
    warehouse: 'Warehouse',
};

const named: Record<string, string> = {
    'user.access_changed': 'changed access rights',
    'user.joined': 'added to the company',
    'group.changed': 'changed',
    'product.archived': 'archived',
    'product.restored': 'restored',
    'partner.archived': 'archived',
    'partner.restored': 'restored',
    'pricelist.archived': 'archived',
    'pricelist.restored': 'restored',
    'location.archived': 'archived',
    'location.restored': 'restored',
    'warehouse.archived': 'archived',
    'warehouse.restored': 'restored',
    'po.approval_requested': 'asked to approve',
    'po.approval_withdrawn': 'withdrew the approval request for',
    'po.approved': 'approved',
    'po.cancelled': 'cancelled',
    'po.closed': 'closed',
    'po.received': 'received goods on',
    'po.refused': 'refused',
    'po.reset_to_draft': 'set back to draft',
    'requisition.approval_requested': 'asked to approve',
    'requisition.approval_withdrawn': 'withdrew the approval request for',
    'requisition.approved': 'approved',
    'requisition.cancelled': 'cancelled',
    'requisition.ordered': 'created purchase orders from',
    'requisition.refused': 'refused',
    'requisition.reset_to_draft': 'set back to draft',
};

/** "created the group Sales: Manager", "invited ana@example.com", ... */
export function describe(entry: HistoryEntry, showRecord = true): string {
    const recordName = (recordLabels[entry.recordType] ?? entry.recordType).toLowerCase();
    const record = showRecord ? ` ${recordName} ${entry.recordLabel}` : '';

    switch (entry.event) {
        case 'created':
            return `created${record}`;
        case 'updated':
            return `changed${record}`;
        case 'deleted':
            return `deleted${record}`;
        case 'invitation.sent':
            return `invited ${entry.recordLabel}`;
        case 'invitation.accepted':
            return `accepted the invitation for ${entry.recordLabel}`;
        case 'product.hidden':
            return `hid${showRecord ? ` product ${entry.recordLabel}` : ''} in this company`;
        case 'product.shown':
            return `showed${showRecord ? ` product ${entry.recordLabel}` : ''} in this company`;
        case 'partner.hidden':
            return `hid${showRecord ? ` contact ${entry.recordLabel}` : ''} in this company`;
        case 'partner.shown':
            return `showed${showRecord ? ` contact ${entry.recordLabel}` : ''} in this company`;
        case 'product.image_changed':
            return `changed the image${showRecord ? ` of product ${entry.recordLabel}` : ''}`;
        case 'product.image_removed':
            return `removed the image${showRecord ? ` of product ${entry.recordLabel}` : ''}`;
        case 'product.image_failed':
            return `uploaded an image${showRecord ? ` for product ${entry.recordLabel}` : ''} that couldn't be processed`;
        case 'stock.received':
            return `received stock${showRecord ? ` of ${entry.recordLabel}` : ''}`;
        case 'stock.adjusted':
            return `adjusted stock${showRecord ? ` of ${entry.recordLabel}` : ''}`;
        case 'stock.transferred':
            return `transferred stock${showRecord ? ` of ${entry.recordLabel}` : ''}`;
        case 'attachment.removed':
            return `removed the attachment ${entry.recordLabel}`;
        case 'attachment.deleted':
            return `deleted the attachment ${entry.recordLabel} for good`;
        case 'data.exported':
            return `exported a list${showRecord ? ` from ${entry.recordLabel}` : ''}`;
        default:
            return `${named[entry.event] ?? entry.event}${record}`;
    }
}

/** "1 entry", "3 entries". */
export function countEntries(count: number): string {
    return `${count} ${count === 1 ? 'entry' : 'entries'}`;
}

const relative = new Intl.RelativeTimeFormat(undefined, { numeric: 'auto' });
const units: [Intl.RelativeTimeFormatUnit, number][] = [
    ['year', 31_536_000],
    ['month', 2_592_000],
    ['week', 604_800],
    ['day', 86_400],
    ['hour', 3_600],
    ['minute', 60],
];

export function timeAgo(iso: string): string {
    const seconds = (new Date(iso).getTime() - Date.now()) / 1000;
    for (const [unit, size] of units) {
        if (Math.abs(seconds) >= size) {
            return relative.format(Math.round(seconds / size), unit);
        }
    }
    return 'just now';
}

/** The day, in the company's timezone when given. */
export function formatDate(iso: string, timeZone?: string): string {
    return new Date(iso).toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric', timeZone });
}

/** The date and time, in the company's timezone when given. */
export function formatDateTime(iso: string, timeZone?: string): string {
    return new Date(iso).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short', timeZone });
}

export function initials(name: string): string {
    return name
        .split(/\s+/)
        .filter(Boolean)
        .slice(0, 2)
        .map((part) => part[0]?.toUpperCase())
        .join('');
}
