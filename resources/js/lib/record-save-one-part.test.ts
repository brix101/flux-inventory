import { describe, expect, it } from 'vite-plus/test';

import { runInOrder, saveSteps, submitPart, type SubmitOptions } from './record-save';

/**
 * The one-part record pages (Categories, Units, Locations, Warehouses, Groups): one form, Save on
 * an existing record and Create on a new one, through the same helpers as products and contacts.
 */

const page = {} as never;
const finish = (options: SubmitOptions) => options.onFinish?.({} as never);

/** A fake `form.put` for one part, recording whether it was sent and whether its defaults moved. */
function onePart(events: ((options: SubmitOptions) => void)[], extra: SubmitOptions = {}) {
    const state = { sent: 0, defaultsMoved: false, ownErrorShown: false };
    const save = () =>
        submitPart(
            (options) => {
                state.sent += 1;
                for (const event of events) event(options);
            },
            {
                ...extra,
                onSuccess: () => {
                    state.defaultsMoved = true;
                },
                onError: () => {
                    state.ownErrorShown = true;
                },
            },
        );
    return { state, save };
}

describe('a one-part record page', () => {
    it('sends nothing when its form is clean', async () => {
        const { state, save } = onePart([finish]);
        const steps = saveSteps([{ dirty: false, editable: true, always: false, save }]);
        expect(await runInOrder(steps.map((step) => step.save))).toBe('saved');
        expect(state.sent).toBe(0);
    });

    it('sends nothing for a read-only user, changed or not, new or not', () => {
        expect(saveSteps([{ dirty: true, editable: false, always: false }])).toHaveLength(0);
        expect(saveSteps([{ dirty: false, editable: false, always: true }])).toHaveLength(0);
    });

    it('sends Create on a new record even before anything is typed, so the missing fields show', () => {
        expect(saveSteps([{ dirty: false, editable: true, always: true }])).toHaveLength(1);
    });

    it("stays marked after a refusal: the defaults don't move, and the page's own error handler still runs", async () => {
        const errors = (options: SubmitOptions) => options.onError?.({ unit: 'Products use this unit.' });
        const { state, save } = onePart([errors, finish]);
        const steps = saveSteps([{ dirty: true, editable: true, save }]);
        expect(await runInOrder(steps.map((step) => step.save))).toBe('refused');
        expect(state.sent).toBe(1);
        expect(state.defaultsMoved).toBe(false);
        expect(state.ownErrorShown).toBe(true);
    });

    it('stays marked after a 403 page', async () => {
        const exception = (options: SubmitOptions) => options.onHttpException?.({} as never);
        const success = (options: SubmitOptions) => options.onSuccess?.(page);
        const { state, save } = onePart([exception, success, finish]);
        expect(await save()).toBe('refused');
        expect(state.defaultsMoved).toBe(false);
    });

    it('moves its defaults once saved, so the badge and Discard go away', async () => {
        const success = (options: SubmitOptions) => options.onSuccess?.(page);
        const { state, save } = onePart([success, finish]);
        expect(await save()).toBe('saved');
        expect(state.defaultsMoved).toBe(true);
    });
});
