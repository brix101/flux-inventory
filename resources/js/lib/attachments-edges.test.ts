import { describe as group, expect, it } from 'vite-plus/test';

import type { Note, NoteAttachment } from '@/types/notes';

import {
    ATTACHMENT_ACCEPT,
    ATTACHMENT_MAX_BYTES,
    ATTACHMENT_MAX_FILES,
    anyProcessing,
    attachmentActionError,
    attachmentPostError,
    attachmentsCameBack,
    fileErrors,
    fileProblem,
    formatFileSize,
    hasPreview,
    isShown,
    pickFiles,
    removedLabel,
} from './attachments';
import { serverTrim } from './notes';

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

const removed = { byName: 'Ana', at: '2026-12-12T08:00:00Z' };

group('limits match the server', () => {
    it('10 files of 10 MiB (attachments::MAX_FILES, MAX_FILE_BYTES = 10 << 20)', () => {
        expect(ATTACHMENT_MAX_FILES).toBe(10);
        expect(ATTACHMENT_MAX_BYTES).toBe(10 << 20);
    });

    it('the picker offers no SVG, GIF or HTML', () => {
        for (const refused of ['svg', 'gif', 'html', 'bmp', 'heic']) {
            expect(ATTACHMENT_ACCEPT.toLowerCase()).not.toContain(refused);
        }
    });
});

group('fileProblem edges', () => {
    it('takes exactly 10 MiB and refuses one byte more (the 11 MB smoke case too)', () => {
        expect(fileProblem(file('a.pdf', 'application/pdf', ATTACHMENT_MAX_BYTES))).toBeNull();
        expect(fileProblem(file('a.pdf', 'application/pdf', ATTACHMENT_MAX_BYTES + 1))).toBe('a.pdf is over 10 MB.');
        expect(fileProblem(file('big.jpg', 'image/jpeg', 11 * 1024 * 1024))).toBe('big.jpg is over 10 MB.');
    });

    it('a 1-byte file is not empty', () => {
        expect(fileProblem(file('a.pdf', 'application/pdf', 1))).toBeNull();
    });

    it('the type wins over the extension when the browser gives one', () => {
        // An SVG renamed to .png still says it's an SVG.
        expect(fileProblem(file('logo.png', 'image/svg+xml'))).not.toBeNull();
        expect(fileProblem(file('page.pdf', 'text/html'))).not.toBeNull();
        // A real JPEG with an odd name passes the quick check (the server reads the content).
        expect(fileProblem(file('scan', 'image/jpeg'))).toBeNull();
    });

    it('without a type, only the last extension counts, in any case', () => {
        expect(fileProblem(file('photo.JPEG', ''))).toBeNull();
        expect(fileProblem(file('photo.Webp', ''))).toBeNull();
        expect(fileProblem(file('report.pdf.exe', ''))).not.toBeNull();
        expect(fileProblem(file('archive.tar.gz', ''))).not.toBeNull();
        expect(fileProblem(file('trailingdot.', ''))).not.toBeNull();
    });

    it('a wrong type is reported before the size', () => {
        expect(fileProblem(file('huge.gif', 'image/gif', ATTACHMENT_MAX_BYTES * 2))).toBe(
            'huge.gif isn’t a JPEG, PNG, WebP or PDF file.',
        );
        expect(fileProblem(file('empty.svg', 'image/svg+xml', 0))).toBe(
            'empty.svg isn’t a JPEG, PNG, WebP or PDF file.',
        );
    });
});

group('pickFiles edges', () => {
    it('nothing added changes nothing', () => {
        const a = file('a.jpg', 'image/jpeg');
        expect(pickFiles([a], [])).toEqual({ files: [a], refused: [] });
    });

    it('the same file twice in one drop is kept once', () => {
        const result = pickFiles([], [file('a.jpg', 'image/jpeg'), file('a.jpg', 'image/jpeg')]);
        expect(result.files).toHaveLength(1);
        expect(result.refused).toEqual([]);
    });

    it('two files with one name but different dates are both kept', () => {
        const result = pickFiles([], [file('a.jpg', 'image/jpeg', 1000, 1), file('a.jpg', 'image/jpeg', 1000, 2)]);
        expect(result.files).toHaveLength(2);
    });

    it('a refused file never takes a place, so good ones after it still fit', () => {
        const nine = Array.from({ length: 9 }, (_, index) => file(`${index}.jpg`, 'image/jpeg'));
        const result = pickFiles(nine, [file('bad.svg', 'image/svg+xml'), file('ok.pdf', 'application/pdf')]);
        expect(result.files).toHaveLength(10);
        expect(result.files[9].name).toBe('ok.pdf');
        expect(result.refused).toEqual(['bad.svg isn’t a JPEG, PNG, WebP or PDF file.']);
    });

    it('11 files at once keep the first 10 in order', () => {
        const eleven = Array.from({ length: 11 }, (_, index) => file(`${index}.pdf`, 'application/pdf'));
        const result = pickFiles([], eleven);
        expect(result.files.map((kept) => kept.name)).toEqual(eleven.slice(0, 10).map((picked) => picked.name));
        expect(result.refused).toEqual(['A note may have at most 10 files: 1 file was left out.']);
    });

    it('a full box still says why a bad file was refused, and keeps both reasons', () => {
        const ten = Array.from({ length: 10 }, (_, index) => file(`${index}.jpg`, 'image/jpeg'));
        const result = pickFiles(ten, [file('x.gif', 'image/gif'), file('y.jpg', 'image/jpeg')]);
        expect(result.files).toHaveLength(10);
        expect(result.refused).toEqual([
            'x.gif isn’t a JPEG, PNG, WebP or PDF file.',
            'A note may have at most 10 files: 1 file was left out.',
        ]);
    });

    it('never changes the list it was given', () => {
        const current = [file('a.jpg', 'image/jpeg')];
        pickFiles(current, [file('b.jpg', 'image/jpeg')]);
        expect(current).toHaveLength(1);
    });
});

group('formatFileSize edges', () => {
    it('boundaries', () => {
        expect(formatFileSize(0)).toBe('0 B');
        expect(formatFileSize(1023)).toBe('1023 B');
        expect(formatFileSize(1024)).toBe('1 KB');
        expect(formatFileSize(1024 * 1024)).toBe('1.0 MB');
        expect(formatFileSize(10 * 1024 * 1024 - 1)).toBe('10.0 MB');
        expect(formatFileSize(11 * 1024 * 1024)).toBe('11 MB');
    });

    // Bug (cosmetic): just under 1 MiB rounds up to "1024 KB" instead of moving to MB.
    it('bug: 1,048,000 bytes read "1024 KB", not "1.0 MB"', () => {
        expect(formatFileSize(1024 * 1024 - 100)).toBe('1.0 MB');
    });
});

group('isShown and hasPreview edges', () => {
    it('a deleted file is neither shown nor previewed, even with removed missing', () => {
        expect(isShown(attachment({ removed, deleted: true }))).toBe(false);
        expect(isShown(attachment({ deleted: true }))).toBe(false);
        expect(hasPreview(attachment({ removed, deleted: true }))).toBe(false);
    });

    it('a ready PDF is shown but has no preview', () => {
        expect(isShown(attachment({ kind: 'pdf' }))).toBe(true);
        expect(hasPreview(attachment({ kind: 'pdf' }))).toBe(false);
    });
});

group('anyProcessing edges', () => {
    it('a processing PDF (never happens, PDFs are ready at once) still polls', () => {
        expect(anyProcessing([note({ attachments: [attachment({ kind: 'pdf', status: 'processing' })] })])).toBe(true);
    });

    it('one processing image among ready ones, in any note, keeps polling', () => {
        const notes = [
            note({ id: 1, attachments: [attachment()] }),
            note({ id: 2, attachments: [attachment({ id: 2 }), attachment({ id: 3, status: 'processing' })] }),
        ];
        expect(anyProcessing(notes)).toBe(true);
    });

    it('a deleted file stops polling', () => {
        expect(anyProcessing([note({ attachments: [attachment({ status: 'processing', deleted: true })] })])).toBe(
            false,
        );
    });

    it('an empty timeline does not poll', () => {
        expect(anyProcessing([])).toBe(false);
    });
});

group('attachmentsCameBack edges', () => {
    it('a files-only note comes back with an empty body', () => {
        const posted = note({ id: 11, body: '', attachments: [attachment()] });
        expect(attachmentsCameBack([posted], 10, '', 1)).toBe(true);
    });

    it('text with outer spaces matches the server-trimmed body', () => {
        const posted = note({ id: 11, body: 'Shelf photo', attachments: [attachment()] });
        expect(attachmentsCameBack([posted], 10, serverTrim('  Shelf photo \n'), 1)).toBe(true);
    });

    it('a check request with the same text and files is not the note', () => {
        const asked = note({ id: 11, kind: 'check_request', body: 'Shelf', attachments: [attachment()] });
        expect(attachmentsCameBack([asked], 10, 'Shelf', 1)).toBe(false);
    });

    it('someone else’s newer text-only note is not the upload', () => {
        const other = note({ id: 12, body: 'Shelf', attachments: [] });
        expect(attachmentsCameBack([other], 10, 'Shelf', 1)).toBe(false);
    });

    it('a note whose payload lacks attachments counts as none', () => {
        const old = { ...note({ id: 11, body: 'Shelf' }), attachments: undefined } as unknown as Note;
        expect(attachmentsCameBack([old], 10, 'Shelf', 0)).toBe(true);
        expect(attachmentsCameBack([old], 10, 'Shelf', 1)).toBe(false);
    });

    it('anything but an array is not the notes', () => {
        expect(attachmentsCameBack(null, 0, '', 1)).toBe(false);
        expect(attachmentsCameBack({ 0: note() }, 0, '', 0)).toBe(false);
        expect(attachmentsCameBack('notes', 0, '', 0)).toBe(false);
    });
});

group('fileErrors edges', () => {
    it('ignores nested and odd keys and empty messages', () => {
        const errors = fileErrors({
            'files.0.name': 'x',
            'files.-1': 'x',
            'files.1x': 'x',
            'files.2': '',
            'files.3': undefined,
            'myfiles.4': 'x',
            'files.10': 'Ten',
        });
        expect([...errors]).toEqual([[10, 'Ten']]);
    });
});

group('removedLabel edges', () => {
    it('uses the company zone across the year end', () => {
        const late = { byName: 'Ana', at: '2026-12-31T20:00:00Z' };
        expect(removedLabel(late, 'Asia/Manila', 'en-GB')).toBe('Removed by Ana, 1 Jan');
        expect(removedLabel(late, 'UTC', 'en-GB')).toBe('Removed by Ana, 31 Dec');
    });

    it('a blank name reads as no name', () => {
        expect(removedLabel({ byName: '', at: removed.at }, 'UTC', 'en-GB')).toBe('Removed, 12 Dec');
    });
});

group('error messages edges', () => {
    it('each status the note box and the chip menus can hit has its own words', () => {
        expect(attachmentPostError(404)).toBe('This record no longer exists.');
        expect(attachmentPostError(0)).toBe('The files couldn’t be uploaded. Try again.');
        expect(attachmentActionError(403)).toBe('You can’t change the files on this record.');
        expect(attachmentActionError(429)).toContain('Wait a moment');
        expect(attachmentActionError(0)).toBe('That didn’t work. Try again.');
    });
});
