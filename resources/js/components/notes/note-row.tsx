import { MessageSquareIcon, UserCheckIcon } from 'lucide-react';
import { memo } from 'react';

import { AttachmentList } from '@/components/notes/attachment-list';
import { NoteText } from '@/components/notes/note-text';
import { Avatar, AvatarFallback } from '@/components/ui/avatar';
import { formatDateTime, initials, timeAgo } from '@/lib/history';
import type { Note } from '@/types/notes';

/**
 * A note in a record's timeline: who wrote it, when, and its text. A check request reads "Ana
 * asked Ben to check" with its message, if any. Files posted with it show under the text.
 */
export const NoteRow = memo(function NoteRow({ note, timeZone }: { note: Note; timeZone: string }) {
    const asked = note.kind === 'check_request' ? note.mentions[0] : undefined;
    const Icon = note.kind === 'check_request' ? UserCheckIcon : MessageSquareIcon;

    return (
        <div className="flex gap-3">
            <Avatar className="size-8">
                <AvatarFallback className="text-xs">{initials(note.userName)}</AvatarFallback>
            </Avatar>
            <div className="flex min-w-0 flex-1 flex-col gap-1 text-sm">
                <div className="flex flex-wrap items-baseline gap-x-2">
                    <span className="font-medium">{note.userName}</span>
                    <span className="inline-flex items-center gap-1 self-center text-muted-foreground">
                        <Icon className="size-3.5" aria-hidden="true" />
                        {note.kind === 'check_request' ? `asked ${asked?.name ?? 'someone'} to check` : 'logged a note'}
                    </span>
                    <span className="text-xs text-muted-foreground" title={formatDateTime(note.createdAt, timeZone)}>
                        {timeAgo(note.createdAt)}
                    </span>
                </div>
                {note.body !== '' && (
                    <div className="rounded-lg bg-muted px-3 py-2">
                        <NoteText body={note.body} mentions={note.mentions} />
                    </div>
                )}
                {(note.attachments ?? []).length > 0 && (
                    <AttachmentList attachments={note.attachments} timeZone={timeZone} />
                )}
            </div>
        </div>
    );
});
