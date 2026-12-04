import { Link, usePage } from '@inertiajs/react';
import { Building2Icon, CheckIcon, ChevronsUpDownIcon } from 'lucide-react';

import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuGroup,
    DropdownMenuItem,
    DropdownMenuLabel,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { SidebarMenu, SidebarMenuButton, SidebarMenuItem, useSidebar } from '@/components/ui/sidebar';
import type { SharedProps } from '@/types';

export function CompanySwitcher() {
    const { props, url } = usePage<SharedProps>();
    const { isMobile } = useSidebar();
    const current = props.companies.find((company) => company.id === props.currentCompanyId);
    const restOfPath = url.split('?')[0].split('/').slice(2).join('/');

    if (!current) {
        return null;
    }

    return (
        <SidebarMenu>
            <SidebarMenuItem>
                <DropdownMenu>
                    <DropdownMenuTrigger render={<SidebarMenuButton size="lg" />}>
                        <div className="flex aspect-square size-8 items-center justify-center rounded-lg bg-sidebar-primary text-sidebar-primary-foreground">
                            <Building2Icon className="size-4" />
                        </div>
                        <div className="grid flex-1 text-left text-sm leading-tight">
                            <span className="truncate font-medium">{current.name}</span>
                            <span className="truncate text-xs text-muted-foreground">{current.code}</span>
                        </div>
                        <ChevronsUpDownIcon className="ml-auto" />
                    </DropdownMenuTrigger>
                    <DropdownMenuContent
                        className="min-w-56"
                        align="start"
                        side={isMobile ? 'bottom' : 'right'}
                        sideOffset={4}
                    >
                        <DropdownMenuGroup>
                            <DropdownMenuLabel className="text-xs text-muted-foreground">Companies</DropdownMenuLabel>
                            {props.companies.map((company) => (
                                <DropdownMenuItem
                                    key={company.id}
                                    render={<Link href={`/${company.code}${restOfPath ? `/${restOfPath}` : ''}`} />}
                                >
                                    {company.name}
                                    {company.id === current.id && <CheckIcon className="ml-auto" />}
                                </DropdownMenuItem>
                            ))}
                        </DropdownMenuGroup>
                    </DropdownMenuContent>
                </DropdownMenu>
            </SidebarMenuItem>
        </SidebarMenu>
    );
}
