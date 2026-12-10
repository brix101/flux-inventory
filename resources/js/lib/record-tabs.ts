/**
 * The tabs of a record page with two parts (the shared details and this company's settings): which
 * one shows and which one a failed Save opens. `components/record/record-tabs.tsx` draws them.
 */

export interface TabState {
    value: string;
    /** The part has field errors from the last Save. */
    invalid: boolean;
}

/** The tab to show: the one chosen while it's still there, else the first. */
export function shownTab(tabs: readonly Pick<TabState, 'value'>[], chosen: string | null): string | null {
    if (chosen !== null && tabs.some((tab) => tab.value === chosen)) return chosen;
    return tabs[0]?.value ?? null;
}

/** The first tab whose part has errors, in page order; `null` when none has. */
export function firstTabWithErrors(tabs: readonly TabState[]): string | null {
    return tabs.find((tab) => tab.invalid)?.value ?? null;
}

/**
 * One of `fields` has an error next to it. A refusal without a field (a 403 shown as a toast)
 * doesn't mark a tab: there's nothing on it to fix.
 */
export function hasFieldErrors(errors: Partial<Record<string, string>>, fields: readonly string[]): boolean {
    return fields.some((field) => !!errors[field]);
}

/** One of `fields` differs from what was loaded or last saved. */
export function changedAmong<T extends object>(data: T, baseline: T, fields: readonly (keyof T)[]): boolean {
    return fields.some((field) => data[field] !== baseline[field]);
}

/** The form's fields except those shown above the tabs. */
export function fieldsExcept<T extends object>(data: T, shownAbove: readonly (keyof T)[]): (keyof T & string)[] {
    return (Object.keys(data) as (keyof T & string)[]).filter((field) => !shownAbove.includes(field));
}
