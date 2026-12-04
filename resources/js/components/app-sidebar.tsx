import { Link, usePage } from '@inertiajs/react';
import { LayoutDashboardIcon, UsersIcon } from 'lucide-react';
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
import type { SharedProps } from '@/types';

interface NavItem {
    title: string;
    path: string;
    icon: ReactNode;
}

const sections: { label: string; items: NavItem[] }[] = [
    { label: 'Overview', items: [{ title: 'Dashboard', path: '', icon: <LayoutDashboardIcon /> }] },
    { label: 'Settings', items: [{ title: 'Members', path: '/settings/members', icon: <UsersIcon /> }] },
];

export function AppSidebar() {
    const { props, url } = usePage<SharedProps>();
    const company = props.companies.find((item) => item.id === props.currentCompanyId);
    const currentPath = url.split('?')[0];

    return (
        <Sidebar collapsible="icon">
            <SidebarHeader>
                <CompanySwitcher />
            </SidebarHeader>
            <SidebarContent>
                {company &&
                    sections.map((section) => (
                        <SidebarGroup key={section.label}>
                            <SidebarGroupLabel>{section.label}</SidebarGroupLabel>
                            <SidebarMenu>
                                {section.items.map((item) => {
                                    const href = `/${company.code}${item.path}`;

                                    return (
                                        <SidebarMenuItem key={item.title}>
                                            <SidebarMenuButton
                                                tooltip={item.title}
                                                isActive={currentPath === href}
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
