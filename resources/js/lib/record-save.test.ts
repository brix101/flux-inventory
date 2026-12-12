import { describe, expect, it } from 'vite-plus/test';

import {
    changedFields,
    isSaveKey,
    isSaveShortcut,
    keepEdits,
    onePartRequest,
    runInOrder,
    saveSteps,
    submitPart,
    type SaveResult,
    type SubmitOptions,
} from './record-save';

/** A step that records its name when it runs and ends with `result`. */
function step(log: string[], name: string, result: SaveResult) {
    return async () => {
        log.push(name);
        return result;
    };
}

describe('saveSteps', () => {
    it('keeps the changed, editable parts in page order', () => {
        const parts = [
            { key: 'shared', dirty: true, editable: true },
            { key: 'settings', dirty: true, editable: true },
        ];
        expect(saveSteps(parts).map((part) => part.key)).toEqual(['shared', 'settings']);
    });

    it('skips clean parts and parts the user may not edit', () => {
        const parts = [
            { key: 'shared', dirty: false, editable: true },
            { key: 'settings', dirty: true, editable: false },
            { key: 'other', dirty: true, editable: true },
        ];
        expect(saveSteps(parts).map((part) => part.key)).toEqual(['other']);
    });

    it('always sends a new record, changed or not, but only when the user may create it', () => {
        expect(saveSteps([{ key: 'new', dirty: false, editable: true, always: true }])).toHaveLength(1);
        expect(saveSteps([{ key: 'new', dirty: false, editable: false, always: true }])).toHaveLength(0);
    });
});

describe('runInOrder', () => {
    it('saves the shared part first, then the settings', async () => {
        const log: string[] = [];
        const result = await runInOrder([step(log, 'shared', 'saved'), step(log, 'settings', 'saved')]);
        expect(result).toBe('saved');
        expect(log).toEqual(['shared', 'settings']);
    });

    it('starts the next save only after the previous one finished', async () => {
        const log: string[] = [];
        let finishShared: (result: SaveResult) => void = () => {};
        const shared = () => {
            log.push('shared started');
            return new Promise<SaveResult>((resolve) => {
                finishShared = resolve;
            });
        };
        const running = runInOrder([shared, step(log, 'settings', 'saved')]);
        await Promise.resolve();
        expect(log).toEqual(['shared started']);
        finishShared('saved');
        await running;
        expect(log).toEqual(['shared started', 'settings']);
    });

    it('sends nothing more after a refusal', async () => {
        const log: string[] = [];
        const result = await runInOrder([step(log, 'shared', 'refused'), step(log, 'settings', 'saved')]);
        expect(result).toBe('refused');
        expect(log).toEqual(['shared']);
    });

    it('sends nothing more after a cancelled confirm', async () => {
        const log: string[] = [];
        const result = await runInOrder([step(log, 'shared', 'cancelled'), step(log, 'settings', 'saved')]);
        expect(result).toBe('cancelled');
        expect(log).toEqual(['shared']);
    });

    it('keeps the shared save when the settings are refused', async () => {
        const log: string[] = [];
        const result = await runInOrder([step(log, 'shared', 'saved'), step(log, 'settings', 'refused')]);
        expect(result).toBe('refused');
        expect(log).toEqual(['shared', 'settings']);
    });

    it('is saved when there is nothing to send', async () => {
        expect(await runInOrder([])).toBe('saved');
    });
});

const press = (key: string, extra: Partial<KeyboardEvent> = {}) => ({
    key,
    code: `Key${key.toUpperCase()}`,
    ctrlKey: false,
    metaKey: false,
    shiftKey: false,
    altKey: false,
    repeat: false,
    isComposing: false,
    ...extra,
});

describe('isSaveShortcut', () => {
    it('takes Ctrl+S and ⌘+S, in either letter case', () => {
        expect(isSaveShortcut(press('s', { ctrlKey: true }))).toBe(true);
        expect(isSaveShortcut(press('s', { metaKey: true }))).toBe(true);
        expect(isSaveShortcut(press('S', { ctrlKey: true }))).toBe(true);
        expect(isSaveShortcut(press('S', { metaKey: true }))).toBe(true);
    });

    it('takes the S key on a layout where it types another letter', () => {
        expect(isSaveShortcut(press('ы', { code: 'KeyS', ctrlKey: true }))).toBe(true);
    });

    it('ignores S alone and other letters', () => {
        expect(isSaveShortcut(press('s'))).toBe(false);
        expect(isSaveShortcut(press('k', { metaKey: true }))).toBe(false);
    });

    it('ignores Shift and Alt', () => {
        expect(isSaveShortcut(press('S', { metaKey: true, shiftKey: true }))).toBe(false);
        expect(isSaveShortcut(press('s', { ctrlKey: true, altKey: true }))).toBe(false);
    });

    it('ignores a key held down and input method composing, though the browser dialog is still stopped', () => {
        const held = press('s', { ctrlKey: true, repeat: true });
        expect(isSaveShortcut(held)).toBe(false);
        expect(isSaveKey(held)).toBe(true);
        expect(isSaveShortcut(press('s', { metaKey: true, isComposing: true }))).toBe(false);
    });
});

describe('runInOrder, when a save fails outright', () => {
    it('stops at a step that throws and lets the error through, so the hook can clear "running"', async () => {
        const log: string[] = [];
        const broken = async (): Promise<SaveResult> => {
            log.push('shared');
            throw new Error('network down');
        };
        await expect(runInOrder([broken, step(log, 'settings', 'saved')])).rejects.toThrow('network down');
        expect(log).toEqual(['shared']);
    });
});

describe('saveSteps, more cases', () => {
    it('sends nothing when every part is clean or read-only', () => {
        const parts = [
            { key: 'shared', dirty: false, editable: true },
            { key: 'settings', dirty: true, editable: false },
        ];
        expect(saveSteps(parts)).toEqual([]);
    });

    it('sends only the settings when only they changed (the shared confirm never asks)', () => {
        const parts = [
            { key: 'shared', dirty: false, editable: true },
            { key: 'settings', dirty: true, editable: true },
        ];
        expect(saveSteps(parts).map((part) => part.key)).toEqual(['settings']);
    });
});

describe('isSaveKey, more cases', () => {
    it('ignores Ctrl+Shift+S and Ctrl+Alt+S (AltGr on Windows)', () => {
        expect(isSaveKey(press('S', { ctrlKey: true, shiftKey: true }))).toBe(false);
        expect(isSaveKey(press('s', { ctrlKey: true, altKey: true }))).toBe(false);
    });

    it('takes ⌘S on a non-Latin layout through the physical key', () => {
        expect(isSaveKey(press('ς', { code: 'KeyS', metaKey: true }))).toBe(true);
    });

    // The physical-key fallback is only for layouts that type no Latin letter: Ctrl+R (reload) on
    // Colemak and Ctrl+O (open) on Dvorak sit where S is on QWERTY.
    it('leaves Ctrl+R on Colemak and Ctrl+O on Dvorak alone (their key sits where S is on QWERTY)', () => {
        expect(isSaveKey(press('r', { code: 'KeyS', ctrlKey: true }))).toBe(false);
        expect(isSaveKey(press('o', { code: 'KeyS', ctrlKey: true }))).toBe(false);
    });
});

describe('isSaveKey without a key', () => {
    it('neither throws nor saves when the keydown has no key (Chrome autofill)', () => {
        const autofill = { ...press('s', { ctrlKey: true }), key: undefined as unknown as string, code: '' };
        expect(() => isSaveKey(autofill)).not.toThrow();
        expect(isSaveKey(autofill)).toBe(false);
    });
});

/** Runs `submitPart` with a fake `form.put` that calls the given visit callbacks in order. */
function settle(events: ((options: SubmitOptions) => void)[], onSuccess = () => {}) {
    return submitPart(
        (options) => {
            for (const event of events) event(options);
        },
        { onSuccess },
    );
}

const page = {} as never;
const success = (options: SubmitOptions) => options.onSuccess?.(page);
const finish = (options: SubmitOptions) => options.onFinish?.({} as never);

describe('submitPart', () => {
    it("is saved when the visit succeeds, and runs the part's onSuccess", async () => {
        let ran = false;
        expect(await settle([success, finish], () => (ran = true))).toBe('saved');
        expect(ran).toBe(true);
    });

    it("is refused on a 403 or 500 page, without the part's onSuccess Inertia still calls", async () => {
        let ran = false;
        const exception = (options: SubmitOptions) => options.onHttpException?.({} as never);
        expect(await settle([exception, success, finish], () => (ran = true))).toBe('refused');
        expect(ran).toBe(false);
    });

    it('is refused on validation errors and on a network failure', async () => {
        const errors = (options: SubmitOptions) => options.onError?.({ name: 'Required.' });
        const network = (options: SubmitOptions) => options.onNetworkError?.(new Error('offline'));
        expect(await settle([errors, finish])).toBe('refused');
        expect(await settle([network, finish])).toBe('refused');
    });

    it('is cancelled when the visit is cancelled or ends without an answer', async () => {
        const cancel = (options: SubmitOptions) => options.onCancel?.();
        expect(await settle([cancel, finish])).toBe('cancelled');
        expect(await settle([finish])).toBe('cancelled');
    });

    it("is refused when the page comes back expired (a 419), without the part's onSuccess", async () => {
        let ran = false;
        const expired = (options: SubmitOptions) =>
            options.onSuccess?.({ props: { status: 'This page expired. Please try again.' } } as never);
        expect(await settle([expired, finish], () => (ran = true))).toBe('refused');
        expect(ran).toBe(false);
    });

    it('keeps the form dirty when the page comes back expired: its defaults are set to nothing new', async () => {
        const calls: unknown[] = [];
        const form = { setDefaults: (...args: unknown[]) => void calls.push(args) } as never;
        const expired = (options: SubmitOptions) =>
            options.onSuccess?.({ props: { status: 'This page expired. Please try again.' } } as never);
        expect(await submitPart((options) => [expired, finish].forEach((event) => event(options)), {}, form)).toBe(
            'refused',
        );
        expect(calls).toEqual([[{}]]);
    });

    it('leaves the form alone when the save went through', async () => {
        const calls: unknown[] = [];
        const form = { setDefaults: (...args: unknown[]) => void calls.push(args) } as never;
        expect(await submitPart((options) => [success, finish].forEach((event) => event(options)), {}, form)).toBe(
            'saved',
        );
        expect(calls).toEqual([]);
    });

    it('is saved when the page comes back without a notice', async () => {
        const plain = (options: SubmitOptions) => options.onSuccess?.({ props: { status: null } } as never);
        expect(await settle([plain, finish])).toBe('saved');
    });

    it('stops the next part after an expired first part', async () => {
        let second = false;
        const expired = (options: SubmitOptions) =>
            options.onSuccess?.({ props: { status: 'This page expired. Please try again.' } } as never);
        const result = await runInOrder([
            () => settle([expired, finish]),
            async () => {
                second = true;
                return 'saved' as const;
            },
        ]);
        expect(result).toBe('refused');
        expect(second).toBe(false);
    });

    it('settles only when the visit finishes', async () => {
        let finished = false;
        const pending = settle([success]).then(() => (finished = true));
        await Promise.resolve();
        await Promise.resolve();
        expect(finished).toBe(false);
        void pending;
    });
});

interface Terms {
    customer_payment_days: string;
    supplier_payment_days: string;
    notes: string;
}

describe('giving a role back and editing notes in one save', () => {
    // A supplier-only contact keeps customer terms of 30 days the server doesn't send (not a customer).
    const built: Terms = { customer_payment_days: '', supplier_payment_days: '15', notes: '' };
    const typed: Terms = { ...built, notes: 'Call first' };
    // The contact save (Customer ticked) answers with the kept terms.
    const afterContactSave: Terms = { ...built, customer_payment_days: '30' };

    it('shows the kept terms again and keeps the notes being typed', () => {
        expect(keepEdits(typed, built, afterContactSave)).toEqual({
            customer_payment_days: '30',
            supplier_payment_days: '15',
            notes: 'Call first',
        });
    });

    it('then sends only the notes, never an empty customer term over the kept 30', () => {
        const shown = keepEdits(typed, built, afterContactSave);
        expect(changedFields(shown, afterContactSave)).toEqual({ notes: 'Call first' });
    });

    it('keeps a field the user changed even when the server has another value', () => {
        const edited: Terms = { ...built, customer_payment_days: '45' };
        expect(keepEdits(edited, built, afterContactSave).customer_payment_days).toBe('45');
    });
});

describe('changedFields', () => {
    it('is empty when nothing changed', () => {
        expect(changedFields(built(), built())).toEqual({});
    });

    function built(): Terms {
        return { customer_payment_days: '', supplier_payment_days: '', notes: '' };
    }
});

describe('onePartRequest', () => {
    it('creates a new record with a post to the list, opening the new record at the top', () => {
        expect(onePartRequest('/alpha/units', null)).toEqual({
            method: 'post',
            url: '/alpha/units',
            preserveScroll: false,
        });
    });

    it('saves an existing record with a put to it, keeping the scroll', () => {
        expect(onePartRequest('/alpha/units', '/alpha/units/7')).toEqual({
            method: 'put',
            url: '/alpha/units/7',
            preserveScroll: true,
        });
    });
});

describe('a one-part save', () => {
    it('sends nothing when clean', () => {
        expect(saveSteps([{ dirty: false, editable: true, always: false }])).toEqual([]);
    });

    it("stays marked after a refusal: the part's onSuccess (which moves the defaults) never runs", async () => {
        let defaultsMoved = false;
        const result = await submitPart(
            (options) => {
                options.onError?.({ name: 'The name has already been taken.' });
                options.onFinish?.({} as never);
            },
            {
                onSuccess: () => {
                    defaultsMoved = true;
                },
            },
        );
        expect(result).toBe('refused');
        expect(defaultsMoved).toBe(false);
    });
});
