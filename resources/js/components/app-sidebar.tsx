import { Link, usePage } from '@inertiajs/react';
import { CheckIcon, ChevronRightIcon, PlusIcon } from 'lucide-react';
import { useState } from 'react';

import { CompanySwitcher } from '@/components/company-switcher';
import { NavUser } from '@/components/nav-user';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuGroup,
    DropdownMenuItem,
    DropdownMenuLabel,
    DropdownMenuSeparator,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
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
    SidebarMenuSub,
    SidebarMenuSubButton,
    SidebarMenuSubItem,
    SidebarRail,
    useSidebar,
} from '@/components/ui/sidebar';
import { useCan } from '@/hooks/use-can';
import { useCurrentCompany } from '@/hooks/use-company';
import {
    apps,
    createAction,
    dashboard,
    findCurrent,
    groupItems,
    pathInCompany,
    visibleApps,
    type NavApp,
} from '@/lib/navigation';
import { cn } from '@/lib/utils';
import { rememberSection, sectionStartsOpen, storedSection } from '@/lib/sidebar-sections';

// The current page is the one place the sidebar uses the accent: its text, on the usual grey row.
const ACTIVE = 'data-active:font-medium data-active:text-sidebar-primary';

export function AppSidebar() {
    const { url } = usePage();
    const company = useCurrentCompany();
    const can = useCan();
    const menu = visibleApps(apps, can);
    const current = findCurrent(menu, url);
    const DashboardIcon = dashboard.icon;

    return (
        <Sidebar collapsible="icon" variant="inset">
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
                                    className={ACTIVE}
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
                                    can={can}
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
    can: (permission: string) => boolean;
}

/** One app: a collapsible list of its pages, or in icon mode its icon opening a menu of them (on hover, click or keyboard). */
function AppSection({ app, companyCode, isCurrent, currentPath, can }: AppSectionProps) {
    const { state, isMobile } = useSidebar();
    const Icon = app.icon;
    const [open, setOpen] = useState(() => sectionStartsOpen(storedSection(app.key), isCurrent));
    const [shownPath, setShownPath] = useState(currentPath);
    // Moving to another page of this app opens it again, so its highlighted item is never hidden.
    if (currentPath !== shownPath) {
        setShownPath(currentPath);
        if (isCurrent) {
            setOpen(true);
        }
    }
    const toggle = (next: boolean) => {
        setOpen(next);
        rememberSection(app.key, next);
    };

    if (state === 'collapsed' && !isMobile) {
        return (
            <SidebarMenuItem>
                <DropdownMenu>
                    <DropdownMenuTrigger
                        openOnHover
                        delay={100}
                        closeDelay={200}
                        render={<SidebarMenuButton isActive={isCurrent} aria-label={app.label} />}
                    >
                        <Icon />
                        <span>{app.label}</span>
                    </DropdownMenuTrigger>
                    <DropdownMenuContent side="right" align="start" className="w-auto min-w-48">
                        <DropdownMenuGroup>
                            <DropdownMenuLabel className="text-sm font-medium text-foreground">
                                {app.label}
                            </DropdownMenuLabel>
                        </DropdownMenuGroup>
                        {groupItems(app.items).map(({ group, items }) => (
                            <DropdownMenuGroup key={group ?? ''}>
                                {group && (
                                    <>
                                        <DropdownMenuSeparator />
                                        <DropdownMenuLabel>{group}</DropdownMenuLabel>
                                    </>
                                )}
                                {items.map((item) => {
                                    const active = item.path === currentPath;

                                    return (
                                        <DropdownMenuItem
                                            key={item.path}
                                            aria-current={active ? 'page' : undefined}
                                            className="aria-[current=page]:font-medium aria-[current=page]:text-primary"
                                            render={<Link href={`/${companyCode}${item.path}`} />}
                                        >
                                            {item.title}
                                            {active && <CheckIcon className="ml-auto" />}
                                        </DropdownMenuItem>
                                    );
                                })}
                            </DropdownMenuGroup>
                        ))}
                    </DropdownMenuContent>
                </DropdownMenu>
            </SidebarMenuItem>
        );
    }

    return (
        <Collapsible open={open} onOpenChange={toggle} render={<SidebarMenuItem />} className="group/collapsible">
            <CollapsibleTrigger render={<SidebarMenuButton tooltip={app.label} />}>
                <Icon />
                <span>{app.label}</span>
                <ChevronRightIcon className="ml-auto transition-transform duration-200 group-data-open/collapsible:rotate-90" />
            </CollapsibleTrigger>
            <CollapsibleContent>
                <SidebarMenuSub>
                    {groupItems(app.items).map(({ group, items }) => [
                        group && (
                            <SidebarMenuSubItem key={`group:${group}`}>
                                <SidebarGroupLabel className="mt-2 h-6 px-2">{group}</SidebarGroupLabel>
                            </SidebarMenuSubItem>
                        ),
                        ...items.map((item) => {
                            const create = createAction(item, can);
                            const active = item.path === currentPath;

                            return (
                                <SidebarMenuSubItem key={item.path}>
                                    <SidebarMenuSubButton
                                        isActive={active}
                                        className={cn(ACTIVE, create && 'pr-8')}
                                        render={<Link href={`/${companyCode}${item.path}`} />}
                                    >
                                        <span>{item.title}</span>
                                    </SidebarMenuSubButton>
                                    {create && (
                                        <Link
                                            href={`/${companyCode}${create.path}`}
                                            aria-label={create.label}
                                            title={create.label}
                                            className={cn(
                                                'absolute top-1 right-1 flex size-5 items-center justify-center rounded-md ring-sidebar-ring outline-hidden group-data-[collapsible=icon]:hidden focus-visible:ring-2 md:pointer-fine:opacity-0 md:pointer-fine:group-focus-within/menu-sub-item:opacity-100 md:pointer-fine:group-hover/menu-sub-item:opacity-100 [&>svg]:size-4',
                                                // The active row (and a hovered one) is already sidebar-accent, so the "+" darkens on hover to stand out.
                                                active
                                                    ? 'text-sidebar-accent-foreground hover:bg-sidebar-foreground/10'
                                                    : 'text-sidebar-foreground hover:bg-sidebar-foreground/10 hover:text-sidebar-accent-foreground',
                                            )}
                                        >
                                            <PlusIcon />
                                        </Link>
                                    )}
                                </SidebarMenuSubItem>
                            );
                        }),
                    ])}
                </SidebarMenuSub>
            </CollapsibleContent>
        </Collapsible>
    );
}
