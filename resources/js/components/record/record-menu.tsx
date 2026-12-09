import { Link, router } from '@inertiajs/react';
import { MoreHorizontalIcon, type LucideIcon } from 'lucide-react';
import { useId, useRef } from 'react';
import { toast } from 'sonner';

import type { Confirm, ConfirmOptions } from '@/components/confirm-dialog';
import { Button } from '@/components/ui/button';
import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { cn } from '@/lib/utils';

interface BaseItem {
    key: string;
    label: string;
    icon?: LucideIcon;
    /** Shown but not chosen, such as Delete on a record still in use; say why in `hint`. */
    disabled?: boolean;
    /** A second line under the label, read with it by screen readers: why it's disabled. */
    hint?: string;
    /** Red, for Delete. Archive stays plain: it can be undone. */
    variant?: 'destructive';
}

/** An item that opens a page, such as Duplicate. */
interface LinkItem extends BaseItem {
    href: string;
}

/** An item that runs an action, such as Archive (which asks first). */
interface ActionItem extends BaseItem {
    onSelect: () => void;
}

export type RecordMenuItem = LinkItem | ActionItem;

interface Props {
    /** Left-out items (`false`, `null`) are skipped; with none left there's no menu. */
    items: (RecordMenuItem | false | null | undefined)[];
    /** While the record saves. */
    disabled?: boolean;
}

/**
 * The record header's "⋯" menu (Archive, Hide here, Duplicate; Sprint 10 adds Ask to check). An
 * action runs once the menu has closed, so a confirm it opens takes the focus and gives it back
 * to the "⋯" button.
 */
export function RecordMenu({ items, disabled }: Props) {
    const pending = useRef<(() => void) | null>(null);
    const id = useId();
    const shown = items.filter((item): item is RecordMenuItem => !!item);

    if (shown.length === 0) return null;

    const runPending = (open: boolean) => {
        if (open) return;
        const action = pending.current;
        pending.current = null;
        action?.();
    };

    return (
        <DropdownMenu onOpenChangeComplete={runPending}>
            <DropdownMenuTrigger
                render={<Button type="button" variant="outline" size="icon" aria-label="More actions" />}
                disabled={disabled}
            >
                <MoreHorizontalIcon />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-auto min-w-40">
                {shown.map((item) => {
                    const Icon = item.icon;
                    const hintId = item.hint ? `${id}-${item.key}-hint` : undefined;
                    // With a hint, the name stays the label and the hint is read once, as its description.
                    // A disabled item fades its icon and label but not the hint, which says why.
                    const common = {
                        disabled: item.disabled,
                        variant: item.variant ?? 'default',
                        'aria-label': item.hint ? item.label : undefined,
                        'aria-describedby': hintId,
                        className: item.hint ? 'items-start data-disabled:opacity-100' : undefined,
                    } as const;
                    const faded = item.hint && item.disabled ? 'opacity-50' : undefined;
                    const content = (
                        <>
                            {Icon && <Icon className={cn(item.hint && 'mt-0.5', faded)} />}
                            <span className="flex flex-col">
                                <span className={faded}>{item.label}</span>
                                {item.hint && (
                                    <span id={hintId} className="max-w-60 text-xs text-muted-foreground">
                                        {item.hint}
                                    </span>
                                )}
                            </span>
                        </>
                    );
                    return 'href' in item ? (
                        <DropdownMenuItem key={item.key} {...common} render={<Link href={item.href} />}>
                            {content}
                        </DropdownMenuItem>
                    ) : (
                        <DropdownMenuItem
                            key={item.key}
                            {...common}
                            onClick={() => {
                                pending.current = item.onSelect;
                            }}
                        >
                            {content}
                        </DropdownMenuItem>
                    );
                })}
            </DropdownMenuContent>
        </DropdownMenu>
    );
}

/**
 * A menu action for an archive-style toggle (Archive/Restore, Hide here/Show here): once the user
 * confirms, it posts to `url` to switch off an `active` record and deletes to switch it back on.
 */
export function confirmThenToggle(confirm: Confirm, url: string, active: boolean, options: ConfirmOptions) {
    return async () => {
        if (!(await confirm(options))) return;
        const visit = {
            preserveScroll: true,
            onError: (errors: Record<string, string>) => toast.error(Object.values(errors)[0]),
        };
        if (active) {
            router.post(url, {}, visit);
        } else {
            router.delete(url, visit);
        }
    };
}

/**
 * A menu action for Delete: once the user confirms, it deletes `url`. The server sends them to the
 * list; a refusal shows as a toast (the first error, unless `onError` says otherwise).
 */
export function confirmThenDelete(
    confirm: Confirm,
    url: string,
    options: ConfirmOptions,
    onError: (errors: Record<string, string>) => void = (errors) => toast.error(Object.values(errors)[0]),
) {
    return async () => {
        if (await confirm(options)) {
            router.delete(url, { onError });
        }
    };
}
