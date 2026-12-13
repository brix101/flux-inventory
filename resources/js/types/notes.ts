/** Notes, Ask to check and notifications (Sprint 12). */

/** A record type notes and notifications point at: the same keys as the server's `records::RecordType`. */
export type NoteRecordType = 'product' | 'partner' | 'purchase_order' | 'requisition';

export type NoteKind = 'note' | 'check_request';

/** A person a note names, as they were called when it was posted. */
export interface Mention {
    id: number;
    name: string;
}

/**
 * A note in a record's timeline (the page's deferred `notes` prop), this company's only. A check
 * request's `body` is its message (may be empty) and `mentions` holds the one person asked.
 */
export interface Note {
    id: number;
    kind: NoteKind;
    /** Plain text with its line breaks. */
    body: string;
    mentions: Mention[];
    userName: string;
    createdAt: string;
    /** The files posted with it, in upload order; empty when none. */
    attachments: NoteAttachment[];
}

/**
 * The props a record page with notes sends for its note box (product, contact and PO pages):
 * whether this user may attach files there (`records::Target::can_attach`; the server checks again).
 */
export interface NotePageProps {
    canAttach?: boolean;
    [key: string]: unknown;
}

export type AttachmentKind = 'image' | 'pdf';

/** An image's WebP versions: `processing` until its job runs, `failed` shows "Preview unavailable". */
export type AttachmentStatus = 'processing' | 'ready' | 'failed';

/** The versions `/{company}/attachments/{id}/{version}` serves; pages only ever load previews in lists. */
export type AttachmentVersion = 'preview' | 'view' | 'original';

/**
 * A file on a note (`attachments::AttachmentEntry`). No storage path or file URL: the page builds
 * `/{company}/attachments/{id}/{version}` from the id.
 */
export interface NoteAttachment {
    id: number;
    /** The cleaned original name, the one the original downloads under. */
    name: string;
    kind: AttachmentKind;
    /** In bytes. */
    size: number;
    status: AttachmentStatus;
    /** Set once removed: a grey "Removed by Ana, 12 Dec" chip with no preview. `byName` is null when the account is gone. */
    removed: { byName: string | null; at: string } | null;
    /** Its files are gone for good (it was removed first). */
    deleted: boolean;
}

/** Someone the `@` and Ask to check pickers offer (`GET /{company}/record-viewers`). */
export interface RecordViewer {
    id: number;
    name: string;
}

export type NotificationKind = 'mentioned' | 'check_requested' | 'approval_requested' | 'approval_decided' | 'late';

/** What a line shows beside the record's name; empty when the reader may no longer view it. */
export interface NotificationData {
    excerpt?: string;
    message?: string;
    number?: string;
    /** An amount as a string, in `company.currency`. */
    amount?: string;
    reason?: string;
    /** An `approval_decided` notification's decision (the line's `decision` reads it). */
    decision?: 'approved' | 'refused';
    /** A late PO's supplier name. */
    supplier?: string;
    /** A late PO's expected date, a calendar day ("2026-12-10"). */
    expectedDate?: string;
}

/** One notification as its reader sees it (`notifications::NotificationLine`). */
export interface NotificationLine {
    id: number;
    company: { id: number; name: string; code: string; currency: string };
    kind: NotificationKind;
    /** "System" when nobody caused it (low stock, later). */
    actorName: string;
    recordType: NoteRecordType;
    /** The record's name; `null` when the reader may no longer view it (or it is gone). */
    label: string | null;
    data: NotificationData;
    /** An `approval_decided` line's decision; kept when the rest is redacted. */
    decision?: 'approved' | 'refused';
    readAt: string | null;
    createdAt: string;
}
