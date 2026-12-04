import { Head } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { AppSidebar } from '@/components/app-sidebar';
import { Providers } from '@/components/providers';
import { Separator } from '@/components/ui/separator';
import { SidebarInset, SidebarProvider, SidebarTrigger } from '@/components/ui/sidebar';

interface Props {
    title: string;
    children: ReactNode;
}

export function AppLayout({ title, children }: Props) {
    return (
        <Providers>
            <Head title={title} />
            <SidebarProvider>
                <AppSidebar />
                <SidebarInset>
                    <header className="flex h-14 shrink-0 items-center gap-2 border-b px-4">
                        <SidebarTrigger className="-ml-1" />
                        <Separator orientation="vertical" className="mr-2 h-4" />
                        <h1 className="text-sm font-medium">{title}</h1>
                    </header>
                    <main className="flex flex-1 flex-col gap-4 p-4 md:p-6">{children}</main>
                </SidebarInset>
            </SidebarProvider>
        </Providers>
    );
}
