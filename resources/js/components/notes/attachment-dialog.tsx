import { DownloadIcon, ImageOffIcon, Trash2Icon } from 'lucide-react';
import type { ComponentProps } from 'react';

import { Button } from '@/components/ui/button';
import {
    Dialog,
    DialogContent,
    DialogDescription,
    DialogFooter,
    DialogHeader,
    DialogTitle,
} from '@/components/ui/dialog';
import { Spinner } from '@/components/ui/spinner';
import { attachmentUrl, formatFileSize } from '@/lib/attachments';
import type { NoteAttachment } from '@/types/notes';

interface Props {
    attachment: NoteAttachment;
    companyCode: string;
    open: boolean;
    onOpenChange: (open: boolean) => void;
    /** Offers Remove (the record's edit permission); the server checks again. */
    onRemove?: () => void;
    busy?: boolean;
    /** Where focus goes once it closes (Base UI's `finalFocus`). */
    finalFocus?: ComponentProps<typeof DialogContent>['finalFocus'];
}

/**
 * An image attachment at its 1600 px view, with Download original and, for editors, Remove. While
 * the image is processing or when its versions failed, the dialog says so and the original still
 * downloads.
 */
export function AttachmentDialog({
    attachment,
    companyCode,
    open,
    onOpenChange,
    onRemove,
    busy = false,
    finalFocus,
}: Props) {
    return (
        <Dialog open={open} onOpenChange={onOpenChange}>
            <DialogContent className="sm:max-w-4xl" finalFocus={finalFocus}>
                <DialogHeader>
                    <DialogTitle className="truncate pr-8">{attachment.name}</DialogTitle>
                    <DialogDescription className="tabular-nums">{formatFileSize(attachment.size)}</DialogDescription>
                </DialogHeader>
                <div className="flex min-h-40 items-center justify-center rounded-md bg-muted">
                    {attachment.status === 'ready' ? (
                        // Its natural size at most (1600 px), smaller only when the screen is.
                        <img
                            src={attachmentUrl(companyCode, attachment.id, 'view')}
                            alt={attachment.name}
                            className="max-h-[70vh] max-w-full rounded-md object-contain"
                        />
                    ) : attachment.status === 'processing' ? (
                        <p className="flex items-center gap-2 text-sm text-muted-foreground" aria-live="polite">
                            <Spinner aria-hidden="true" />
                            Processing…
                        </p>
                    ) : (
                        <p className="flex items-center gap-2 text-sm text-muted-foreground">
                            <ImageOffIcon className="size-4" aria-hidden="true" />
                            Preview unavailable
                        </p>
                    )}
                </div>
                <DialogFooter>
                    {onRemove && (
                        <Button type="button" variant="outline" disabled={busy} onClick={onRemove}>
                            <Trash2Icon aria-hidden="true" />
                            Remove
                        </Button>
                    )}
                    <Button
                        variant="outline"
                        nativeButton={false}
                        render={<a href={attachmentUrl(companyCode, attachment.id, 'original')} download />}
                    >
                        <DownloadIcon aria-hidden="true" />
                        Download original
                    </Button>
                </DialogFooter>
            </DialogContent>
        </Dialog>
    );
}
