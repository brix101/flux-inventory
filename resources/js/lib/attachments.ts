import type { AttachmentStatus, AttachmentVersion, Note, NoteAttachment } from '@/types/notes';

/** The most files one note may carry (`attachments::MAX_FILES`). */
export const ATTACHMENT_MAX_FILES = 10;

/** The largest file, in bytes (`attachments::MAX_FILE_BYTES`, 10 MiB). */
export const ATTACHMENT_MAX_BYTES = 10 * 1024 * 1024;

/** What the file picker offers; the server checks the content, not the name. */
export const ATTACHMENT_ACCEPT = 'image/jpeg,image/png,image/webp,application/pdf,.jpg,.jpeg,.png,.webp,.pdf';

/** What the picker and the paperclip's hint say the server takes. */
export const ATTACHMENT_HINT = 'JPEG, PNG, WebP or PDF, up to 10 MB each';

const TYPES = new Set(['image/jpeg', 'image/png', 'image/webp', 'application/pdf']);
const EXTENSIONS = new Set(['jpg', 'jpeg', 'png', 'webp', 'pdf']);

/** The parts of a `File` the checks read (a plain object in tests). */
export interface PickedFile {
    name: string;
    size: number;
    type: string;
    lastModified?: number;
}

/**
 * Why the note box won't take this file before sending it, or `null`. A quick check of the type
 * (by its type or, when the browser gives none, its extension) and size; the server still checks
 * the content and has the last word.
 */
export function fileProblem(file: PickedFile): string | null {
    const extension = file.name.includes('.') ? file.name.split('.').pop()!.toLowerCase() : '';
    const known = file.type === '' ? EXTENSIONS.has(extension) : TYPES.has(file.type);
    if (!known) return `${file.name} isn’t a JPEG, PNG, WebP or PDF file.`;
    if (file.size > ATTACHMENT_MAX_BYTES) return `${file.name} is over 10 MB.`;
    if (file.size === 0) return `${file.name} is empty.`;
    return null;
}

/**
 * The files to keep after picking or dropping `added` on top of `current`: each new file that
 * passes [`fileProblem`], skipping one already picked (same name, size and date), up to
 * [`ATTACHMENT_MAX_FILES`]. `refused` says why the others were left out.
 */
export function pickFiles<T extends PickedFile>(current: T[], added: T[]): { files: T[]; refused: string[] } {
    const files = [...current];
    const refused: string[] = [];
    let over = 0;
    for (const file of added) {
        if (files.some((kept) => sameFile(kept, file))) continue;
        const problem = fileProblem(file);
        if (problem) {
            refused.push(problem);
        } else if (files.length >= ATTACHMENT_MAX_FILES) {
            over += 1;
        } else {
            files.push(file);
        }
    }
    if (over > 0) {
        const left = over === 1 ? '1 file was' : `${over} files were`;
        refused.push(`A note may have at most ${ATTACHMENT_MAX_FILES} files: ${left} left out.`);
    }
    return { files, refused };
}

function sameFile(a: PickedFile, b: PickedFile): boolean {
    return a.name === b.name && a.size === b.size && a.lastModified === b.lastModified;
}

/** A file's size as a chip shows it: "512 B", "84 KB", "2.4 MB" (1 KB = 1024 bytes, as the limit). */
export function formatFileSize(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`;
    // Just under 1 MiB rounds to 1024 KB: that reads as "1.0 MB".
    const kilobytes = Math.round(bytes / 1024);
    if (kilobytes < 1024) return `${kilobytes} KB`;
    const megabytes = bytes / (1024 * 1024);
    return `${megabytes < 10 ? megabytes.toFixed(1) : Math.round(megabytes)} MB`;
}

/** Where a version of an attachment is served: `/{company}/attachments/{id}/{version}`. */
export function attachmentUrl(companyCode: string, id: number, version: AttachmentVersion): string {
    return `/${companyCode}/attachments/${id}/${version}`;
}

/**
 * Where a PDF chip goes, opened in a new tab (with `rel="noopener noreferrer"`): the PDF inline.
 * One place to change if PDFs should download instead.
 */
export function pdfOpenUrl(companyCode: string, id: number): string {
    return attachmentUrl(companyCode, id, 'view');
}

/** Remove (`POST`) and Delete for good (`DELETE`). */
export function removalUrl(companyCode: string, id: number): string {
    return `/${companyCode}/attachments/${id}/removal`;
}

export function deleteFilesUrl(companyCode: string, id: number): string {
    return `/${companyCode}/attachments/${id}/file`;
}

/** A removed file's grey chip: "Removed by Ana, 12 Dec" (the day in the company's zone). */
export function removedLabel(
    removed: NonNullable<NoteAttachment['removed']>,
    timeZone?: string,
    locale?: string,
): string {
    const day = new Date(removed.at).toLocaleDateString(locale, { day: 'numeric', month: 'short', timeZone });
    return removed.byName ? `Removed by ${removed.byName}, ${day}` : `Removed, ${day}`;
}

/**
 * A grey chip's text after the name. A file deleted for good keeps who removed it and when (the
 * only name and date sent: the deletion's own aren't), then says its files are gone: "Removed by
 * Ana, 12 Dec · Deleted for good".
 */
export function removedChipLabel(attachment: NoteAttachment, timeZone?: string, locale?: string): string {
    const removed = attachment.removed ? removedLabel(attachment.removed, timeZone, locale) : 'Removed';
    return attachment.deleted ? `${removed} · Deleted for good` : removed;
}

/** Whether the file still shows as a file: not removed (nor deleted, which comes after). */
export function isShown(attachment: NoteAttachment): boolean {
    return attachment.removed === null && !attachment.deleted;
}

/** Whether a small preview can load: a shown image whose versions are ready. */
export function hasPreview(attachment: NoteAttachment): boolean {
    return isShown(attachment) && attachment.kind === 'image' && attachment.status === 'ready';
}

/**
 * Whether the page should keep reloading its notes: some shown image is still processing. Stops
 * once every preview is ready or failed (or the file was removed meanwhile).
 */
export function anyProcessing(notes: Note[] | undefined): boolean {
    return (notes ?? []).some((note) =>
        (note.attachments ?? []).some((attachment) => isShown(attachment) && attachment.status === 'processing'),
    );
}

/** How often the note box reloads its notes while an image is processing. */
export const POLL_EVERY_MS = 2000;

/**
 * How many reloads before the note box gives up (about 2 minutes): the tile keeps "Processing…"
 * and reloading the page shows the result. A new upload starts the count again.
 */
export const POLL_LIMIT = 60;

/** Whether to reload the notes once more, after `polls` reloads since the last upload (or page load). */
export function keepPolling(notes: Note[] | undefined, polls: number): boolean {
    return polls < POLL_LIMIT && anyProcessing(notes);
}

/** Each attachment's status, to tell when a preview finishes between two loads of the notes. */
export function previewStatuses(attachments: NoteAttachment[]): Record<number, AttachmentStatus> {
    return Object.fromEntries(attachments.map((attachment) => [attachment.id, attachment.status]));
}

/**
 * What a screen reader hears when previews finish: "Preview ready: shelf.jpg" or "Preview
 * unavailable: shelf.jpg" for each shown image that was processing in `before`; `''` when none did.
 */
export function previewAnnouncement(before: Record<number, AttachmentStatus>, attachments: NoteAttachment[]): string {
    return attachments
        .filter((attachment) => isShown(attachment) && before[attachment.id] === 'processing')
        .flatMap((attachment) => {
            if (attachment.status === 'ready') return [`Preview ready: ${attachment.name}`];
            if (attachment.status === 'failed') return [`Preview unavailable: ${attachment.name}`];
            return [];
        })
        .join('. ');
}

/**
 * Whether the notes after posting hold the note just sent with its files: newer than `afterId`,
 * with the text sent (already trimmed as the server trims it, `''` for files only) and as many
 * files. A visit that ends without it (an expired session) keeps the box as it was.
 */
export function attachmentsCameBack(notes: unknown, afterId: number, body: string, fileCount: number): boolean {
    if (!Array.isArray(notes)) return false;
    return (notes as Note[]).some(
        (note) =>
            note.kind === 'note' &&
            note.id > afterId &&
            note.body === body &&
            (note.attachments ?? []).length === fileCount,
    );
}

/** The server's errors for each picked file (`files.{index}`), by index. */
export function fileErrors(errors: Record<string, string | undefined>): Map<number, string> {
    const byIndex = new Map<number, string>();
    for (const [key, message] of Object.entries(errors)) {
        const match = /^files\.(\d+)$/.exec(key);
        if (match && message) byIndex.set(Number(match[1]), message);
    }
    return byIndex;
}

/** The toast when the server refuses an upload outright (no field to show it next to). */
export function attachmentPostError(status: number): string {
    switch (status) {
        case 429:
            return 'You have attached files many times in the last minute. Wait a moment and try again.';
        case 403:
            return 'You can no longer attach files to this record.';
        case 404:
            return 'This record no longer exists.';
        case 413:
            return 'The files are too large to send. Each may be at most 10 MB.';
        default:
            return 'The files couldn’t be uploaded. Try again.';
    }
}

/** The toast when Remove or Delete for good is refused outright. */
export function attachmentActionError(status: number): string {
    switch (status) {
        case 429:
            return 'You have removed many files in the last minute. Wait a moment and try again.';
        case 403:
            return 'You can’t change the files on this record.';
        case 404:
            return 'This file no longer exists.';
        default:
            return 'That didn’t work. Try again.';
    }
}
