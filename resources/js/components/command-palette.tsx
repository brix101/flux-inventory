import { router, usePage } from '@inertiajs/react';
import { Building2Icon, SearchIcon } from 'lucide-react';
import { useEffect, useState } from 'react';

import { Button } from '@/components/ui/button';
import {
    Command,
    CommandDialog,
    CommandEmpty,
    CommandGroup,
    CommandInput,
    CommandItem,
    CommandList,
} from '@/components/ui/command';
import { Kbd } from '@/components/ui/kbd';
import { useCan } from '@/hooks/use-can';
import { useCurrentCompany } from '@/hooks/use-company';
import { apps, dashboard, switchCompanyHref, visibleApps } from '@/lib/navigation';
import type { SharedProps } from '@/types';

/** ⌘K / Ctrl+K: jump to any page in the user's menu, or switch company. */
export function CommandPalette() {
    const { props } = usePage<SharedProps>();
    const companies = props.companies ?? [];
    const company = useCurrentCompany();
    const can = useCan();
    const [open, setOpen] = useState(false);
    const [shortcut, setShortcut] = useState('Ctrl K');

    useEffect(() => {
        if (/Mac|iPhone|iPad/.test(navigator.platform)) {
            setShortcut('⌘K');
        }

        const onKeyDown = (event: KeyboardEvent) => {
            if (event.key.toLowerCase() === 'k' && (event.metaKey || event.ctrlKey)) {
                event.preventDefault();
                setOpen((wasOpen) => !wasOpen);
            }
        };
        document.addEventListener('keydown', onKeyDown);

        return () => document.removeEventListener('keydown', onKeyDown);
    }, []);

    if (!company) {
        return null;
    }

    const menu = visibleApps(apps, can);
    const otherCompanies = companies.filter((item) => item.id !== company.id);
    const go = (href: string) => {
        setOpen(false);
        router.visit(href);
    };
    const DashboardIcon = dashboard.icon;

    return (
        <>
            <Button
                variant="outline"
                size="sm"
                className="text-muted-foreground"
                aria-label="Jump to a page or company"
                onClick={() => setOpen(true)}
            >
                <SearchIcon />
                <span className="hidden sm:inline">Jump to</span>
                <Kbd className="hidden sm:inline-flex">{shortcut}</Kbd>
            </Button>
            <CommandDialog
                open={open}
                onOpenChange={setOpen}
                title="Jump to"
                description="Go to a page or switch company"
            >
                <Command>
                    <CommandInput placeholder="Go to a page or company…" />
                    <CommandList>
                        <CommandEmpty>Nothing matches.</CommandEmpty>
                        <CommandGroup heading="Pages">
                            <CommandItem
                                value={dashboard.title}
                                onSelect={() => go(`/${company.code}${dashboard.path}`)}
                            >
                                <DashboardIcon />
                                {dashboard.title}
                            </CommandItem>
                            {menu.flatMap((app) =>
                                app.items.map((item) => (
                                    <CommandItem
                                        key={`${app.key}${item.path}`}
                                        value={`${app.label} ${item.title}`}
                                        onSelect={() => go(`/${company.code}${item.path}`)}
                                    >
                                        <app.icon />
                                        <span className="text-muted-foreground">{app.label} /</span>
                                        {item.title}
                                    </CommandItem>
                                )),
                            )}
                        </CommandGroup>
                        {otherCompanies.length > 0 && (
                            <CommandGroup heading="Companies">
                                {otherCompanies.map((other) => (
                                    <CommandItem
                                        key={other.id}
                                        value={`Switch to ${other.name} ${other.code}`}
                                        onSelect={() => go(switchCompanyHref(other.code))}
                                    >
                                        <Building2Icon />
                                        Switch to {other.name}
                                    </CommandItem>
                                ))}
                            </CommandGroup>
                        )}
                    </CommandList>
                </Command>
            </CommandDialog>
        </>
    );
}
