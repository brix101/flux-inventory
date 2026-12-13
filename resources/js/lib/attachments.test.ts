import { describe as group, expect, it } from 'vite-plus/test';

import type { Note, NoteAttachment } from '@/types/notes';

import {
    ATTACHMENT_MAX_BYTES,
    anyProcessing,
    attachmentActionError,
    attachmentPostError,
    attachmentsCameBack,
    attachmentUrl,
    deleteFilesUrl,
    fileErrors,
    fileProblem,
    formatFileSize,
    hasPreview,
    keepPolling,
    pdfOpenUrl,
    pickFiles,
    POLL_EVERY_MS,
    POLL_LIMIT,
    previewAnnouncement,
    previewStatuses,
    removalUrl,
    removedChipLabel,
    removedLabel,
} from './attachments';

const file = (name: string, type: string, size = 1000, lastModified = 1) => ({ name, type, size, lastModified });

const attachment = (overrides: Partial<NoteAttachment> = {}): NoteAttachment => ({
    id: 1,
    name: 'shelf.jpg',
    kind: 'image',
    size: 1000,
    status: 'ready',
    removed: null,
    deleted: false,
    ...overrides,
});

const note = (overrides: Partial<Note> = {}): Note => ({
    id: 10,
    kind: 'note',
    body: '',
    mentions: [],
    userName: 'Ana',
    createdAt: '2026-12-12T08:00:00Z',
    attachments: [],
    ...overrides,
});

group('fileProblem', () => {
    it('takes JPEG, PNG, WebP and PDF files up to 10 MB', () => {
        expect(fileProblem(file('a.jpg', 'image/jpeg'))).toBeNull();
        expect(fileProblem(file('a.png', 'image/png'))).toBeNull();
        expect(fileProblem(file('a.webp', 'image/webp'))).toBeNull();
        expect(fileProblem(file('a.pdf', 'application/pdf', ATTACHMENT_MAX_BYTES))).toBeNull();
    });

    it('refuses other types, by type or (without one) by extension', () => {
        expect(fileProblem(file('drawing.svg', 'image/svg+xml'))).toBe(
            'drawing.svg isn’t a JPEG, PNG, WebP or PDF file.',
        );
        expect(fileProblem(file('pixel.gif', 'image/gif'))).not.toBeNull();
        expect(fileProblem(file('setup.exe', ''))).not.toBeNull();
        expect(fileProblem(file('README', ''))).not.toBeNull();
        expect(fileProblem(file('SCAN.PDF', ''))).toBeNull();
        // A renamed .exe still says it's a program: refused, whatever its name.
        expect(fileProblem(file('photo.jpg', 'application/x-msdownload'))).not.toBeNull();
    });

    it('refuses files over 10 MB and empty ones', () => {
        expect(fileProblem(file('big.jpg', 'image/jpeg', ATTACHMENT_MAX_BYTES + 1))).toBe('big.jpg is over 10 MB.');
        expect(fileProblem(file('empty.pdf', 'application/pdf', 0))).toBe('empty.pdf is empty.');
    });
});

group('pickFiles', () => {
    it('adds good files and says why the others were left out', () => {
        const result = pickFiles([], [file('a.jpg', 'image/jpeg'), file('b.svg', 'image/svg+xml')]);
        expect(result.files.map((kept) => kept.name)).toEqual(['a.jpg']);
        expect(result.refused).toEqual(['b.svg isn’t a JPEG, PNG, WebP or PDF file.']);
    });

    it('skips a file picked twice', () => {
        const a = file('a.jpg', 'image/jpeg');
        const result = pickFiles([a], [file('a.jpg', 'image/jpeg'), file('a.jpg', 'image/jpeg', 2000)]);
        expect(result.files).toHaveLength(2);
        expect(result.refused).toEqual([]);
    });

    it('keeps at most 10 files', () => {
        const nine = Array.from({ length: 9 }, (_, index) => file(`${index}.jpg`, 'image/jpeg'));
        const result = pickFiles(nine, [
            file('x.jpg', 'image/jpeg'),
            file('y.jpg', 'image/jpeg'),
            file('z.pdf', 'application/pdf'),
        ]);
        expect(result.files).toHaveLength(10);
        expect(result.files[9].name).toBe('x.jpg');
        expect(result.refused).toEqual(['A note may have at most 10 files: 2 files were left out.']);
        expect(pickFiles(result.files, [file('w.jpg', 'image/jpeg')]).refused).toEqual([
            'A note may have at most 10 files: 1 file was left out.',
        ]);
    });
});

group('formatFileSize', () => {
    it('reads in B, KB and MB', () => {
        expect(formatFileSize(512)).toBe('512 B');
        expect(formatFileSize(84 * 1024)).toBe('84 KB');
        expect(formatFileSize(2.4 * 1024 * 1024)).toBe('2.4 MB');
        expect(formatFileSize(ATTACHMENT_MAX_BYTES)).toBe('10 MB');
    });

    it('moves to MB once a size rounds to 1024 KB', () => {
        expect(formatFileSize(1023 * 1024)).toBe('1023 KB');
        expect(formatFileSize(1024 * 1024 - 512)).toBe('1.0 MB');
        expect(formatFileSize(1024 * 1024 - 513)).toBe('1023 KB');
    });
});

group('urls', () => {
    it('builds each version and action from the id, never a storage path', () => {
        expect(attachmentUrl('alpha', 7, 'preview')).toBe('/alpha/attachments/7/preview');
        expect(attachmentUrl('alpha', 7, 'original')).toBe('/alpha/attachments/7/original');
        expect(pdfOpenUrl('alpha', 7)).toBe('/alpha/attachments/7/view');
        expect(removalUrl('alpha', 7)).toBe('/alpha/attachments/7/removal');
        expect(deleteFilesUrl('alpha', 7)).toBe('/alpha/attachments/7/file');
    });
});

group('removedLabel', () => {
    it('names who removed it and the day in the company zone', () => {
        const removed = { byName: 'Ana', at: '2026-12-12T20:00:00Z' };
        expect(removedLabel(removed, 'UTC', 'en-GB')).toBe('Removed by Ana, 12 Dec');
        expect(removedLabel(removed, 'Asia/Manila', 'en-GB')).toBe('Removed by Ana, 13 Dec');
        expect(removedLabel({ byName: null, at: removed.at }, 'UTC', 'en-GB')).toBe('Removed, 12 Dec');
    });
});

group('removedChipLabel', () => {
    const removed = { byName: 'Dana Lim', at: '2026-12-13T08:00:00Z' };

    it('names the removal, and says when the files are gone for good', () => {
        expect(removedChipLabel(attachment({ removed }), 'UTC', 'en-GB')).toBe('Removed by Dana Lim, 13 Dec');
        expect(removedChipLabel(attachment({ removed, deleted: true }), 'UTC', 'en-GB')).toBe(
            'Removed by Dana Lim, 13 Dec · Deleted for good',
        );
        expect(removedChipLabel(attachment({ deleted: true }), 'UTC', 'en-GB')).toBe('Removed · Deleted for good');
    });
});

group('hasPreview', () => {
    it('only for a shown image that is ready', () => {
        expect(hasPreview(attachment())).toBe(true);
        expect(hasPreview(attachment({ status: 'processing' }))).toBe(false);
        expect(hasPreview(attachment({ status: 'failed' }))).toBe(false);
        expect(hasPreview(attachment({ kind: 'pdf' }))).toBe(false);
        expect(hasPreview(attachment({ removed: { byName: 'Ana', at: '2026-12-12T08:00:00Z' } }))).toBe(false);
    });
});

group('anyProcessing', () => {
    it('polls while a shown image is processing, and stops otherwise', () => {
        expect(anyProcessing(undefined)).toBe(false);
        expect(anyProcessing([note()])).toBe(false);
        expect(anyProcessing([note({ attachments: [attachment({ status: 'processing' })] })])).toBe(true);
        expect(anyProcessing([note({ attachments: [attachment({ status: 'failed' })] })])).toBe(false);
        const removed = attachment({
            status: 'processing',
            removed: { byName: 'Ana', at: '2026-12-12T08:00:00Z' },
        });
        expect(anyProcessing([note({ attachments: [removed] })])).toBe(false);
        // A payload without the key (an older page still open) reads as no files.
        expect(anyProcessing([{ ...note(), attachments: undefined } as unknown as Note])).toBe(false);
    });
});

group('keepPolling', () => {
    const processing = [note({ attachments: [attachment({ status: 'processing' })] })];

    it('polls while an image is processing, for at most POLL_LIMIT reloads', () => {
        expect(keepPolling(processing, 0)).toBe(true);
        expect(keepPolling(processing, POLL_LIMIT - 1)).toBe(true);
        expect(keepPolling(processing, POLL_LIMIT)).toBe(false);
        expect(keepPolling([note()], 0)).toBe(false);
        expect(POLL_LIMIT * POLL_EVERY_MS).toBe(120_000);
    });
});

group('previewAnnouncement', () => {
    const before = previewStatuses([
        attachment({ id: 1, status: 'processing' }),
        attachment({ id: 2, status: 'processing' }),
    ]);

    it('announces previews that finished since the last load', () => {
        expect(previewAnnouncement(before, [attachment({ id: 1 }), attachment({ id: 2, status: 'processing' })])).toBe(
            'Preview ready: shelf.jpg',
        );
        expect(
            previewAnnouncement(before, [
                attachment({ id: 1, status: 'failed' }),
                attachment({ id: 2, name: 'b.jpg' }),
            ]),
        ).toBe('Preview unavailable: shelf.jpg. Preview ready: b.jpg');
    });

    it('stays quiet for files already ready, still processing or removed meanwhile', () => {
        expect(previewAnnouncement(previewStatuses([attachment()]), [attachment()])).toBe('');
        expect(previewAnnouncement(before, [attachment({ id: 1, status: 'processing' })])).toBe('');
        const removed = { byName: 'Ana', at: '2026-12-12T08:00:00Z' };
        expect(previewAnnouncement(before, [attachment({ id: 1, removed })])).toBe('');
        expect(previewAnnouncement({}, [attachment({ id: 3 })])).toBe('');
    });
});

group('attachmentsCameBack', () => {
    const posted = note({ id: 11, body: 'Shelf', attachments: [attachment(), attachment({ id: 2 })] });

    it('finds the new note with its text and files', () => {
        expect(attachmentsCameBack([posted], 10, 'Shelf', 2)).toBe(true);
    });

    it('not an older note, other text, another count or no notes at all', () => {
        expect(attachmentsCameBack([posted], 11, 'Shelf', 2)).toBe(false);
        expect(attachmentsCameBack([posted], 10, 'Other', 2)).toBe(false);
        expect(attachmentsCameBack([posted], 10, 'Shelf', 3)).toBe(false);
        expect(attachmentsCameBack(undefined, 10, 'Shelf', 2)).toBe(false);
    });
});

group('fileErrors', () => {
    it('reads files.{index} keys only', () => {
        const errors = fileErrors({ 'files.0': 'Bad', 'files.3': 'Too big', files: 'Too many', body: 'x' });
        expect([...errors]).toEqual([
            [0, 'Bad'],
            [3, 'Too big'],
        ]);
    });
});

group('errors', () => {
    it('gives a message for each refusal', () => {
        expect(attachmentPostError(429)).toContain('Wait a moment');
        expect(attachmentPostError(403)).toContain('no longer attach');
        expect(attachmentPostError(413)).toContain('10 MB');
        expect(attachmentPostError(500)).toBe('The files couldn’t be uploaded. Try again.');
        expect(attachmentActionError(404)).toBe('This file no longer exists.');
    });
});
