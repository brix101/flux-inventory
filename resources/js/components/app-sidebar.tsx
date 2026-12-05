import { Link, usePage } from '@inertiajs/react';
import { ChevronRightIcon } from 'lucide-react';

import { CompanySwitcher } from '@/components/company-switcher';
import { NavUser } from '@/components/nav-user';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import {
    Sidebar,
    SidebarContent,
    SidebarFooter,
    SidebarGroup,
    SidebarHeader,
    SidebarMenu,
    SidebarMenuButton,
    SidebarMenuItem,
    SidebarMenuSub,
    SidebarMenuSubButton,
    SidebarMenuSubItem,
    SidebarRail,
    useSidebar,
} from '@/components/ui/sidebar';
import { useCan } from '@/hooks/use-can';
import { useCurrentCompany } from '@/hooks/use-company';
import { apps, dashboard, findCurrent, pathInCompany, visibleApps, type NavApp } from '@/lib/navigation';

export function AppSidebar() {
    const { url } = usePage();
    const company = useCurrentCompany();
    const can = useCan();
    const menu = visibleApps(apps, can);
    const current = findCurrent(menu, url);
    const DashboardIcon = dashboard.icon;

    return (
        <Sidebar collapsible="icon">
            <SidebarHeader>
                <CompanySwitcher />
            </SidebarHeader>
            <SidebarContent>
                {company && (
                    <SidebarGroup>
                        <SidebarMenu>
                            <SidebarMenuItem>
                                <SidebarMenuButton
                                    tooltip={dashboard.title}
                                    isActive={pathInCompany(url) === dashboard.path}
                                    render={<Link href={`/${company.code}${dashboard.path}`} />}
                                >
                                    <DashboardIcon />
                                    <span>{dashboard.title}</span>
                                </SidebarMenuButton>
                            </SidebarMenuItem>
                            {menu.map((app) => (
                                <AppSection
                                    key={app.key}
                                    app={app}
                                    companyCode={company.code}
                                    isCurrent={current?.app.key === app.key}
                                    currentPath={current?.item.path}
                                />
                            ))}
                        </SidebarMenu>
                    </SidebarGroup>
                )}
            </SidebarContent>
            <SidebarFooter>
                <NavUser />
            </SidebarFooter>
            <SidebarRail />
        </Sidebar>
    );
}

interface AppSectionProps {
    app: NavApp;
    companyCode: string;
    isCurrent: boolean;
    currentPath?: string;
}

/** One app: a collapsible list of its pages, or in icon mode its icon linking to its first page. */
function AppSection({ app, companyCode, isCurrent, currentPath }: AppSectionProps) {
    const { state, isMobile } = useSidebar();
    const Icon = app.icon;

    if (state === 'collapsed' && !isMobile) {
        return (
            <SidebarMenuItem>
                <SidebarMenuButton
                    tooltip={app.label}
                    isActive={isCurrent}
                    render={<Link href={`/${companyCode}${app.items[0].path}`} />}
                >
                    <Icon />
                    <span>{app.label}</span>
                </SidebarMenuButton>
            </SidebarMenuItem>
        );
    }

    return (
        <Collapsible defaultOpen={isCurrent} render={<SidebarMenuItem />} className="group/collapsible">
            <CollapsibleTrigger render={<SidebarMenuButton tooltip={app.label} />}>
                <Icon />
                <span>{app.label}</span>
                <ChevronRightIcon className="ml-auto transition-transform duration-200 group-data-open/collapsible:rotate-90" />
            </CollapsibleTrigger>
            <CollapsibleContent>
                <SidebarMenuSub>
                    {app.items.map((item) => (
                        <SidebarMenuSubItem key={item.path}>
                            <SidebarMenuSubButton
                                isActive={item.path === currentPath}
                                render={<Link href={`/${companyCode}${item.path}`} />}
                            >
                                <span>{item.title}</span>
                            </SidebarMenuSubButton>
                        </SidebarMenuSubItem>
                    ))}
                </SidebarMenuSub>
            </CollapsibleContent>
        </Collapsible>
    );
}
