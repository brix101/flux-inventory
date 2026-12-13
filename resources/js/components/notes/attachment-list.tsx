import { router, usePage } from '@inertiajs/react';
import { DownloadIcon, FileTextIcon, ImageIcon, ImageOffIcon, MoreHorizontalIcon, Trash2Icon } from 'lucide-react';
import { useRef, useState } from 'react';
import { toast } from 'sonner';

import { useConfirm } from '@/components/confirm-dialog';
import { AttachmentDialog } from '@/components/notes/attachment-dialog';
import { Button } from '@/components/ui/button';
import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Spinner } from '@/components/ui/spinner';
import { useCompany } from '@/hooks/use-company';
import {
    attachmentActionError,
    attachmentUrl,
    deleteFilesUrl,
    formatFileSize,
    hasPreview,
    isShown,
    pdfOpenUrl,
    previewAnnouncement,
    previewStatuses,
    removalUrl,
    removedChipLabel,
} from '@/lib/attachments';
import { cn } from '@/lib/utils';
import type { SharedProps } from '@/types';
import type { Note, NoteAttachment, NotePageProps } from '@/types/notes';

/**
 * A note's files, under its text: image previews (256 px, loaded lazily) that open the 1600 px
 * view in a dialog, PDF chips that open in a new tab, and grey chips for removed files. Editors of
 * the record get Remove; super admins also get Delete for good on a removed file. One live region
 * says when a preview finishes processing.
 */
export function AttachmentList({ attachments, timeZone }: { attachments: NoteAttachment[]; timeZone: string }) {
    const company = useCompany();
    const { props } = usePage<SharedProps & NotePageProps>();
    const canRemove = props.canAttach === true;
    const superAdmin = props.auth.user?.is_super_admin === true;
    const confirm = useConfirm();
    const root = useRef<HTMLDivElement>(null);
    const [running, setRunning] = useState<number | null>(null);
    // The dialog stays mounted once opened, so it closes with its animation even after its image
    // was removed; `opened` is the image as it was when opened, in case it no longer shows.
    const [opened, setOpened] = useState<NoteAttachment | null>(null);
    const [dialogOpen, setDialogOpen] = useState(false);
    const statusKey = attachments.map((attachment) => `${attachment.id}:${attachment.status}`).join(',');
    const [seen, setSeen] = useState(() => ({ key: statusKey, statuses: previewStatuses(attachments) }));
    const [announcement, setAnnouncement] = useState('');

    // Statuses changed since the last render (a poll brought a preview): announce what finished.
    if (seen.key !== statusKey) {
        const message = previewAnnouncement(seen.statuses, attachments);
        setSeen({ key: statusKey, statuses: previewStatuses(attachments) });
        if (message !== '') setAnnouncement(message);
    }

    if (attachments.length === 0) return null;

    const images = attachments.filter((attachment) => isShown(attachment) && attachment.kind === 'image');
    const chips = attachments.filter((attachment) => !isShown(attachment) || attachment.kind === 'pdf');
    const viewed = opened && (images.find((attachment) => attachment.id === opened.id) ?? opened);

    // The grey chip a file became, or else the list, so focus doesn't fall back to the page.
    const chipOrList = (id: number): HTMLElement | null =>
        root.current?.querySelector<HTMLElement>(`[data-attachment-id="${id}"]`) ?? root.current;

    const focusIfLost = (id: number) =>
        requestAnimationFrame(() => {
            const active = document.activeElement;
            if (active === null || active === document.body || !active.isConnected) chipOrList(id)?.focus();
        });

    const visit = (attachment: NoteAttachment, done: (notes: Note[]) => boolean) => ({
        // Beside the record's Save: an async visit never cancels it or gets cancelled by it.
        async: true,
        preserveScroll: true,
        // Only the timeline changes (the file and its History entry).
        only: ['notes', 'history', 'status'],
        onStart: () => setRunning(attachment.id),
        onFinish: () => setRunning(null),
        onError: (errors: Record<string, string>) => {
            toast.error(Object.values(errors)[0] ?? attachmentActionError(0));
        },
        onHttpException: (response: { status: number }) => {
            toast.error(attachmentActionError(response.status));
            return false;
        },
        onNetworkError: () => {
            toast.error(attachmentActionError(0));
            return false;
        },
        onSuccess: (page: { props: Record<string, unknown> }) => {
            const notes = Array.isArray(page.props.notes) ? (page.props.notes as Note[]) : [];
            if (done(notes)) {
                // From the dialog, its `finalFocus` moves focus to the grey chip; from a chip's menu,
                // the "⋯" button that had focus is gone, so the chip takes it.
                if (opened?.id === attachment.id) setDialogOpen(false);
                focusIfLost(attachment.id);
                return;
            }
            // A refused Delete for good comes back as a flash error, toasted by `listenForFlashToasts`.
            // An expired session sends the page back with a notice and changes nothing.
            const status = page.props.status;
            if (typeof status === 'string' && status !== '') toast.error(status);
        },
    });

    const find = (notes: Note[], id: number) =>
        notes.flatMap((note) => note.attachments ?? []).find((attachment) => attachment.id === id);

    const remove = async (attachment: NoteAttachment) => {
        const confirmed = await confirm({
            title: `Remove ${attachment.name}?`,
            description: 'It stays in the note as removed, and only a super admin can still open it.',
            confirmLabel: 'Remove',
            destructive: true,
        });
        if (!confirmed) return;
        router.post(
            removalUrl(company.code, attachment.id),
            {},
            visit(attachment, (notes) => find(notes, attachment.id)?.removed != null),
        );
    };

    const deleteForGood = async (attachment: NoteAttachment) => {
        const confirmed = await confirm({
            title: `Delete ${attachment.name} for good?`,
            description: 'Its files are deleted and can’t be brought back. The note keeps its name.',
            confirmLabel: 'Delete for good',
            destructive: true,
        });
        if (!confirmed) return;
        router.delete(
            deleteFilesUrl(company.code, attachment.id),
            visit(attachment, (notes) => find(notes, attachment.id)?.deleted === true),
        );
    };

    return (
        <div ref={root} tabIndex={-1} className="flex flex-col gap-2 pt-1 outline-none">
            {images.length > 0 && (
                <ul className="flex flex-wrap gap-2" aria-label="Images">
                    {images.map((attachment) => (
                        <li key={attachment.id}>
                            <ImageTile
                                attachment={attachment}
                                companyCode={company.code}
                                onOpen={() => {
                                    setOpened(attachment);
                                    setDialogOpen(true);
                                }}
                            />
                        </li>
                    ))}
                </ul>
            )}
            {chips.length > 0 && (
                <ul className="flex flex-wrap gap-2" aria-label="Files">
                    {chips.map((attachment) => (
                        <li key={attachment.id} className="min-w-0">
                            {isShown(attachment) ? (
                                <PdfChip
                                    attachment={attachment}
                                    companyCode={company.code}
                                    busy={running === attachment.id}
                                    onRemove={canRemove ? () => remove(attachment) : undefined}
                                />
                            ) : (
                                <RemovedChip
                                    attachment={attachment}
                                    companyCode={company.code}
                                    timeZone={timeZone}
                                    superAdmin={superAdmin}
                                    busy={running === attachment.id}
                                    onDelete={() => deleteForGood(attachment)}
                                />
                            )}
                        </li>
                    ))}
                </ul>
            )}
            {viewed && (
                <AttachmentDialog
                    attachment={viewed}
                    companyCode={company.code}
                    open={dialogOpen}
                    onOpenChange={setDialogOpen}
                    onRemove={canRemove && isShown(viewed) ? () => remove(viewed) : undefined}
                    busy={running === viewed.id}
                    // Removed while open: its tile is gone, so focus goes to the grey chip it became.
                    finalFocus={() => (images.some((image) => image.id === viewed.id) ? true : chipOrList(viewed.id))}
                />
            )}
            <span role="status" className="sr-only">
                {announcement}
            </span>
        </div>
    );
}

/** A 96 px tile: the preview once ready, "Processing…" or "Preview unavailable" until then. */
function ImageTile({
    attachment,
    companyCode,
    onOpen,
}: {
    attachment: NoteAttachment;
    companyCode: string;
    onOpen: () => void;
}) {
    return (
        <button
            type="button"
            onClick={onOpen}
            title={`${attachment.name} · ${formatFileSize(attachment.size)}`}
            aria-label={`View ${attachment.name}`}
            className="flex size-24 cursor-zoom-in items-center justify-center overflow-hidden rounded-md border bg-muted text-center text-xs text-muted-foreground outline-none transition-colors hover:border-foreground/30 focus-visible:ring-3 focus-visible:ring-ring/50"
        >
            {hasPreview(attachment) ? (
                <img
                    src={attachmentUrl(companyCode, attachment.id, 'preview')}
                    alt={attachment.name}
                    loading="lazy"
                    className="size-full object-cover"
                />
            ) : attachment.status === 'processing' ? (
                <span className="flex flex-col items-center gap-1 px-2">
                    <Spinner aria-hidden="true" />
                    Processing…
                </span>
            ) : (
                <span className="flex flex-col items-center gap-1 px-2">
                    <ImageOffIcon className="size-4" aria-hidden="true" />
                    Preview unavailable
                </span>
            )}
        </button>
    );
}

const CHIP = 'flex h-8 max-w-full items-center gap-2 rounded-md border pr-1 pl-2 text-sm';

/** A PDF: icon, name and size, opening the PDF in a new tab; "⋯" offers Download and Remove. */
function PdfChip({
    attachment,
    companyCode,
    busy,
    onRemove,
}: {
    attachment: NoteAttachment;
    companyCode: string;
    busy: boolean;
    onRemove?: () => void;
}) {
    return (
        <div className={cn(CHIP, 'bg-background')}>
            <a
                href={pdfOpenUrl(companyCode, attachment.id)}
                target="_blank"
                rel="noopener noreferrer"
                className="flex min-w-0 items-center gap-2 rounded-sm outline-none hover:underline focus-visible:ring-3 focus-visible:ring-ring/50"
            >
                <FileTextIcon className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
                <span className="truncate">{attachment.name}</span>
                <span className="shrink-0 text-xs text-muted-foreground tabular-nums">
                    {formatFileSize(attachment.size)}
                </span>
            </a>
            <ChipMenu
                label={attachment.name}
                busy={busy}
                items={[
                    {
                        key: 'download',
                        label: 'Download original',
                        icon: DownloadIcon,
                        href: attachmentUrl(companyCode, attachment.id, 'original'),
                    },
                    onRemove && { key: 'remove', label: 'Remove', icon: Trash2Icon, onSelect: onRemove },
                ]}
            />
        </div>
    );
}

/**
 * A removed file: a grey chip with no preview, "shelf.jpg · Removed by Ana, 12 Dec". Only a super
 * admin can still download it, and delete its files for good.
 */
function RemovedChip({
    attachment,
    companyCode,
    timeZone,
    superAdmin,
    busy,
    onDelete,
}: {
    attachment: NoteAttachment;
    companyCode: string;
    timeZone: string;
    superAdmin: boolean;
    busy: boolean;
    onDelete: () => void;
}) {
    const Icon = attachment.kind === 'pdf' ? FileTextIcon : ImageIcon;
    const actions = superAdmin && !attachment.deleted;

    return (
        <div
            data-attachment-id={attachment.id}
            tabIndex={-1}
            className={cn(
                CHIP,
                'h-auto min-h-8 bg-muted py-1 text-muted-foreground outline-none focus-visible:ring-3 focus-visible:ring-ring/50',
                !actions && 'pr-2',
            )}
        >
            <Icon className="size-4 shrink-0" aria-hidden="true" />
            {/* Only the name is cut; who removed it and when always shows, on a second line if need be. */}
            <span className="flex min-w-0 flex-1 flex-wrap items-baseline gap-x-1">
                <span className="max-w-full truncate line-through decoration-muted-foreground/50">
                    {attachment.name}
                </span>
                <span>· {removedChipLabel(attachment, timeZone)}</span>
            </span>
            {actions && (
                <ChipMenu
                    label={attachment.name}
                    busy={busy}
                    items={[
                        {
                            key: 'download',
                            label: 'Download original',
                            icon: DownloadIcon,
                            href: attachmentUrl(companyCode, attachment.id, 'original'),
                        },
                        {
                            key: 'delete',
                            label: 'Delete for good',
                            icon: Trash2Icon,
                            onSelect: onDelete,
                            destructive: true,
                        },
                    ]}
                />
            )}
        </div>
    );
}

type ChipItem = {
    key: string;
    label: string;
    icon: typeof DownloadIcon;
    destructive?: boolean;
} & ({ href: string } | { onSelect: () => void });

/**
 * A chip's "⋯" menu. An action runs once the menu has closed, so its confirm takes the focus and
 * gives it back to the "⋯" button (as `RecordMenu` does).
 */
function ChipMenu({ label, busy, items }: { label: string; busy: boolean; items: (ChipItem | undefined)[] }) {
    const pending = useRef<(() => void) | null>(null);
    const shown = items.filter((item): item is ChipItem => item !== undefined);

    return (
        <DropdownMenu
            onOpenChangeComplete={(open) => {
                if (open) return;
                const action = pending.current;
                pending.current = null;
                action?.();
            }}
        >
            <DropdownMenuTrigger
                render={
                    <Button type="button" variant="ghost" size="icon-xs" aria-label={`More actions for ${label}`} />
                }
                disabled={busy}
            >
                {busy ? <Spinner /> : <MoreHorizontalIcon />}
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-auto min-w-40">
                {shown.map((item) => {
                    const Icon = item.icon;
                    return 'href' in item ? (
                        <DropdownMenuItem key={item.key} render={<a href={item.href} download />}>
                            <Icon />
                            {item.label}
                        </DropdownMenuItem>
                    ) : (
                        <DropdownMenuItem
                            key={item.key}
                            variant={item.destructive ? 'destructive' : 'default'}
                            onClick={() => {
                                pending.current = item.onSelect;
                            }}
                        >
                            <Icon />
                            {item.label}
                        </DropdownMenuItem>
                    );
                })}
            </DropdownMenuContent>
        </DropdownMenu>
    );
}
