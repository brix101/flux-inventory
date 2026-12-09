import type { ReactNode } from 'react';

interface Props {
    title: string;
    /** A line under the title, such as the email of a user. */
    description?: ReactNode;
    /** Buttons for the record (Save, Delete, Confirm, ...). */
    actions?: ReactNode;
    /** A `StatusBar` for records with a workflow. */
    status?: ReactNode;
    /** The previous/next arrows (`RecordPager`), at the right end, after the actions. */
    pager?: ReactNode;
}

export function RecordHeader({ title, description, actions, status, pager }: Props) {
    return (
        <div className="flex flex-col gap-3 border-b pb-4">
            <div className="flex flex-wrap items-start justify-between gap-3">
                <div className="grid min-w-0 leading-tight">
                    <h2 className="truncate text-lg font-semibold">{title}</h2>
                    {description && <span className="text-sm text-muted-foreground">{description}</span>}
                </div>
                {(actions || pager) && (
                    <div className="flex flex-wrap items-center gap-2">
                        {actions}
                        {pager}
                    </div>
                )}
            </div>
            {status}
        </div>
    );
}
