import { Link, usePage } from '@inertiajs/react';
import { HistoryIcon, LayoutDashboardIcon, ShieldCheckIcon, UsersIcon } from 'lucide-react';
import type { ReactNode } from 'react';

import { CompanySwitcher } from '@/components/company-switcher';
import { NavUser } from '@/components/nav-user';
import {
    Sidebar,
    SidebarContent,
    SidebarFooter,
    SidebarGroup,
    SidebarGroupLabel,
    SidebarHeader,
    SidebarMenu,
    SidebarMenuButton,
    SidebarMenuItem,
    SidebarRail,
} from '@/components/ui/sidebar';
import { useCan } from '@/hooks/use-can';
import type { SharedProps } from '@/types';

interface NavItem {
    title: string;
    path: string;
    icon: ReactNode;
    permission?: string;
}

const sections: { label: string; items: NavItem[] }[] = [
    { label: 'Overview', items: [{ title: 'Dashboard', path: '', icon: <LayoutDashboardIcon /> }] },
    {
        label: 'Settings',
        items: [
            { title: 'Users', path: '/settings/users', icon: <UsersIcon />, permission: 'users:view' },
            { title: 'Groups', path: '/settings/groups', icon: <ShieldCheckIcon />, permission: 'roles:manage' },
            { title: 'Audit log', path: '/settings/audit', icon: <HistoryIcon />, permission: 'audit:view' },
        ],
    },
];

export function AppSidebar() {
    const { props, url } = usePage<SharedProps>();
    const company = props.companies.find((item) => item.id === props.currentCompanyId);
    const currentPath = url.split('?')[0];
    const can = useCan();
    const visibleSections = sections
        .map((section) => ({
            ...section,
            items: section.items.filter((item) => !item.permission || can(item.permission)),
        }))
        .filter((section) => section.items.length > 0);

    return (
        <Sidebar collapsible="icon">
            <SidebarHeader>
                <CompanySwitcher />
            </SidebarHeader>
            <SidebarContent>
                {company &&
                    visibleSections.map((section) => (
                        <SidebarGroup key={section.label}>
                            <SidebarGroupLabel>{section.label}</SidebarGroupLabel>
                            <SidebarMenu>
                                {section.items.map((item) => {
                                    const href = `/${company.code}${item.path}`;

                                    return (
                                        <SidebarMenuItem key={item.title}>
                                            <SidebarMenuButton
                                                tooltip={item.title}
                                                isActive={
                                                    item.path ? currentPath.startsWith(href) : currentPath === href
                                                }
                                                render={<Link href={href} />}
                                            >
                                                {item.icon}
                                                <span>{item.title}</span>
                                            </SidebarMenuButton>
                                        </SidebarMenuItem>
                                    );
                                })}
                            </SidebarMenu>
                        </SidebarGroup>
                    ))}
            </SidebarContent>
            <SidebarFooter>
                <NavUser />
            </SidebarFooter>
            <SidebarRail />
        </Sidebar>
    );
}
