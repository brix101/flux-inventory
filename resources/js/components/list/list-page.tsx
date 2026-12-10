import type { ReactNode } from 'react';

import { AppLayout } from '@/layouts/app-layout';

interface Props {
    title: string;
    description?: ReactNode;
    /** The main button, such as "+ New" or "+ Invite". */
    action?: ReactNode;
    children: ReactNode;
}

/** A list screen: the title row with its main button, then the toolbar, table and pagination. */
export function ListPage({ title, description, action, children }: Props) {
    return (
        <AppLayout title={title}>
            <div className="mb-2 flex flex-wrap items-start justify-between gap-3">
                <div className="grid gap-1">
                    <h2 className="text-xl font-semibold">{title}</h2>
                    {description && <p className="text-sm text-muted-foreground">{description}</p>}
                </div>
                {action && <div className="flex items-center gap-2">{action}</div>}
            </div>
            {/* Toolbar, table and pagination read as one block: closer to each other than to the title. */}
            <div className="flex min-w-0 flex-col gap-3">{children}</div>
        </AppLayout>
    );
}
