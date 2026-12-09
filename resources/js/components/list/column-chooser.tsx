import { Columns3Icon } from 'lucide-react';

import { Button } from '@/components/ui/button';
import {
    DropdownMenu,
    DropdownMenuCheckboxItem,
    DropdownMenuContent,
    DropdownMenuGroup,
    DropdownMenuItem,
    DropdownMenuLabel,
    DropdownMenuSeparator,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import type { ChoosableColumn } from '@/lib/list-columns';

interface Props {
    /** The columns that can be hidden, in table order. */
    columns: ChoosableColumn[];
    /** Keys of the shown columns. */
    shown: Set<string>;
    onChange: (key: string, shown: boolean) => void;
    /** Whether a column offered here differs from its default, so Reset has something to do. */
    changed: boolean;
    onReset: () => void;
}

/** The list table's "Choose columns" menu: a checkbox per column that can be hidden, then Reset. */
export function ColumnChooser({ columns, shown, onChange, changed, onReset }: Props) {
    return (
        <DropdownMenu>
            <DropdownMenuTrigger
                render={<Button type="button" variant="ghost" size="icon-sm" aria-label="Choose columns" />}
            >
                <Columns3Icon />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-auto min-w-44">
                <DropdownMenuGroup>
                    <DropdownMenuLabel>Columns</DropdownMenuLabel>
                    {/* Checkbox items keep the menu open (Base UI's `closeOnClick` is false for them). */}
                    {columns.map((column) => (
                        <DropdownMenuCheckboxItem
                            key={column.key}
                            checked={shown.has(column.key)}
                            onCheckedChange={(checked) => onChange(column.key, checked)}
                        >
                            {column.label}
                        </DropdownMenuCheckboxItem>
                    ))}
                </DropdownMenuGroup>
                <DropdownMenuSeparator />
                <DropdownMenuItem disabled={!changed} onClick={onReset}>
                    Reset to default
                </DropdownMenuItem>
            </DropdownMenuContent>
        </DropdownMenu>
    );
}
