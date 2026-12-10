import { Head, usePage } from '@inertiajs/react';
import { useEffect, type ReactNode } from 'react';
import { toast } from 'sonner';

import { AppBreadcrumbs } from '@/components/app-breadcrumbs';
import { AppSidebar } from '@/components/app-sidebar';
import { CommandPalette } from '@/components/command-palette';
import { NotificationBell } from '@/components/notification-bell';
import { Providers } from '@/components/providers';
import { useCurrentCompany } from '@/hooks/use-company';
import { Separator } from '@/components/ui/separator';
import { SidebarInset, SidebarProvider, SidebarTrigger } from '@/components/ui/sidebar';
import { apps, breadcrumbTrail, findCurrent, type Crumb } from '@/lib/navigation';
import type { SharedProps } from '@/types';

interface Props {
    /** The browser tab title, and the only crumb on a page outside the menu that adds none. */
    title: string;
    /** What the page adds after the menu's crumbs, such as the record: `[{ label: 'Ana Reyes' }]`. */
    breadcrumbs?: Crumb[];
    /** Buttons on the right of the top bar. */
    actions?: ReactNode;
    /** On a record page, the list it came from (`useBackToList`): the menu item's crumb links there. */
    listHref?: string;
    children: ReactNode;
}

export function AppLayout({ title, breadcrumbs, actions, listHref, children }: Props) {
    const { props, url } = usePage<SharedProps>();
    const company = useCurrentCompany();
    const status = props.status;
    const current = findCurrent(apps, url);
    const trail = breadcrumbTrail(company?.code ?? '', company ? current : null, breadcrumbs, title, listHref);

    // A session notice such as "This page expired" (a 419 redirects back with it). Keyed on the text, so a
    // deferred-props load doesn't show it again; the id keeps one toast if the page remounts.
    useEffect(() => {
        if (status) {
            toast.warning(status, { id: 'status' });
        }
    }, [status]);

    return (
        <Providers>
            <Head title={title} />
            <SidebarProvider>
                <AppSidebar />
                {/* min-w-0: a wide list table scrolls inside its own box instead of widening the page. */}
                <SidebarInset className="min-w-0">
                    {/* The same side padding as the page below, so the trail lines up with the page title. */}
                    <header className="flex h-14 shrink-0 items-center gap-2 border-b px-4 md:px-6">
                        <SidebarTrigger className="-ml-1" />
                        <Separator
                            orientation="vertical"
                            className="mr-2 data-vertical:h-4 data-vertical:self-center"
                        />
                        <AppBreadcrumbs trail={trail} />
                        <div className="ml-auto flex shrink-0 items-center gap-2">
                            {actions}
                            <CommandPalette />
                            <NotificationBell />
                        </div>
                    </header>
                    <main className="flex flex-1 flex-col gap-4 p-4 md:p-6">{children}</main>
                </SidebarInset>
            </SidebarProvider>
        </Providers>
    );
}
