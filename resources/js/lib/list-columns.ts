/** What the column chooser needs to know about a list column (a `Column` has all of it). */
export interface ChoosableColumn {
    key: string;
    label: string;
    link?: boolean;
    fixed?: boolean;
    hiddenByDefault?: boolean;
}

/** The columns a user shows or hides against their defaults, by column key (`{"sku": false}`). */
export type ColumnChanges = Record<string, boolean>;

/** The part of `localStorage` the chooser uses; tests pass a fake. */
export type ColumnStorage = Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>;

/** The localStorage key of one user's choice for one list, the same in every company. */
export function listColumnsKey(userId: number, listName: string) {
    return `list-columns:${userId}:${listName}`;
}

/** The column holding the record link: the one marked `link`, else the first. */
export function linkColumnKey(columns: ChoosableColumn[]): string | undefined {
    return (columns.find((column) => column.link) ?? columns[0])?.key;
}

/** The columns offered in the chooser, in table order: not the link column, row actions (no label) or `fixed` ones. */
export function hideableColumns<C extends ChoosableColumn>(columns: C[]): C[] {
    const link = linkColumnKey(columns);
    return columns.filter((column) => column.key !== link && column.label !== '' && !column.fixed);
}

function shownByDefault(column: ChoosableColumn) {
    return !column.hiddenByDefault;
}

/** Whether a column is shown by the user's change, else its default. Own keys only: `toString` is a column key, not a change. */
function isShown(column: ChoosableColumn, changes: ColumnChanges) {
    return Object.hasOwn(changes, column.key) ? changes[column.key] : shownByDefault(column);
}

/** The columns shown: every column that can't be hidden, the others by the stored change or else their default. */
export function shownColumns<C extends ChoosableColumn>(columns: C[], changes: ColumnChanges): C[] {
    const hideable = new Set(hideableColumns(columns).map((column) => column.key));
    return columns.filter((column) => !hideable.has(column.key) || isShown(column, changes));
}

/** Whether a column offered on this page differs from its default, so "Reset to default" has something to do here. */
export function hasOfferedChanges(columns: ChoosableColumn[], changes: ColumnChanges) {
    return hideableColumns(columns).some((column) => isShown(column, changes) !== shownByDefault(column));
}

/**
 * "Reset to default": drops the changes for the columns offered on this page and keeps the others,
 * such as a column the user only sees in another company.
 */
export function withoutOfferedChanges(columns: ChoosableColumn[], changes: ColumnChanges): ColumnChanges {
    const offered = new Set(hideableColumns(columns).map((column) => column.key));
    return Object.fromEntries(Object.entries(changes).filter(([key]) => !offered.has(key)));
}

/**
 * The changes after showing or hiding one column. A choice equal to the default is dropped, so a
 * later change of default reaches the user. Keys for columns this page didn't receive are kept: the
 * same list can offer more columns in another company, where the user has more permissions.
 */
export function withColumnChange(
    columns: ChoosableColumn[],
    changes: ColumnChanges,
    key: string,
    shown: boolean,
): ColumnChanges {
    const column = columns.find((item) => item.key === key);
    const others = Object.entries(changes).filter(([other]) => other !== key);
    // Built with `fromEntries`, so a key like `__proto__` stays a plain entry instead of setting the prototype.
    return Object.fromEntries(column && shown === shownByDefault(column) ? others : [...others, [key, shown]]);
}

/** Reads stored changes; anything that isn't an object of booleans (broken JSON included) counts as none. */
export function parseColumnChanges(raw: string | null): ColumnChanges {
    if (raw === null) return {};
    let value: unknown;
    try {
        value = JSON.parse(raw);
    } catch {
        return {};
    }
    if (typeof value !== 'object' || value === null || Array.isArray(value)) return {};
    return Object.fromEntries(
        Object.entries(value).filter((entry): entry is [string, boolean] => typeof entry[1] === 'boolean'),
    );
}

/** The browser's localStorage, or null without a window or when the browser blocks it. */
export function browserStorage(): ColumnStorage | null {
    if (typeof window === 'undefined') return null;
    try {
        return window.localStorage;
    } catch {
        return null;
    }
}

export function readColumnChanges(storage: ColumnStorage | null, key: string | null): ColumnChanges {
    if (!storage || key === null) return {};
    try {
        return parseColumnChanges(storage.getItem(key));
    } catch {
        return {};
    }
}

/** Stores the changes, or removes the key when there are none ("Reset to default"). */
export function storeColumnChanges(storage: ColumnStorage | null, key: string | null, changes: ColumnChanges) {
    if (!storage || key === null) return;
    try {
        if (Object.keys(changes).length === 0) {
            storage.removeItem(key);
        } else {
            storage.setItem(key, JSON.stringify(changes));
        }
    } catch {
        // Storage can be full or blocked (private mode); the choice just lasts until the page is left.
    }
}
