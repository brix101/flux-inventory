import { router, usePage } from '@inertiajs/react';
import { defaultFilter } from 'cmdk';
import { Building2Icon, PackageIcon, SearchIcon } from 'lucide-react';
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
import { useRecordSearch } from '@/hooks/use-record-search';
import { apps, dashboard, switchCompanyHref, visibleApps } from '@/lib/navigation';
import type { SharedProps } from '@/types';

const PRODUCT_LIMIT = 5;
const PRODUCT_VALUE = 'product:';

/** Products keep the server's order: every one scores the same, so cmdk's sort leaves them as they came. */
const filter = (value: string, search: string, keywords?: string[]) =>
    value.startsWith(PRODUCT_VALUE) ? 1 : defaultFilter(value, search, keywords);

/** ⌘K / Ctrl+K: jump to any page in the user's menu, open a product, or switch company. */
export function CommandPalette() {
    const { props } = usePage<SharedProps>();
    const companies = props.companies ?? [];
    const company = useCurrentCompany();
    const can = useCan();
    const [open, setOpen] = useState(false);
    const [shortcut, setShortcut] = useState('Ctrl K');
    const [query, setQuery] = useState('');
    const searchProducts = open && company !== null && query.trim().length >= 2 && can('products:view');
    const { results } = useRecordSearch(
        company ? `/${company.code}/products/search` : undefined,
        query,
        searchProducts,
    );
    const products = searchProducts ? results.slice(0, PRODUCT_LIMIT) : [];

    useEffect(() => {
        if (/Mac|iPhone|iPad/.test(navigator.platform)) {
            setShortcut('⌘K');
        }

        const onKeyDown = (event: KeyboardEvent) => {
            if (event.key.toLowerCase() === 'k' && (event.metaKey || event.ctrlKey)) {
                event.preventDefault();
                setOpen((wasOpen) => !wasOpen);
                setQuery('');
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
    const changeOpen = (isOpen: boolean) => {
        setOpen(isOpen);
        if (!isOpen) {
            setQuery('');
        }
    };
    const go = (href: string) => {
        changeOpen(false);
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
                onOpenChange={changeOpen}
                title="Jump to"
                description="Go to a page, open a product or switch company"
            >
                <Command filter={filter}>
                    <CommandInput
                        placeholder="Go to a page, product or company…"
                        value={query}
                        onValueChange={setQuery}
                    />
                    <CommandList>
                        <CommandEmpty>Nothing matches.</CommandEmpty>
                        {products.length > 0 && (
                            <CommandGroup heading="Products" forceMount>
                                {products.map((product) => (
                                    <CommandItem
                                        key={product.value}
                                        value={`${PRODUCT_VALUE}${product.value}`}
                                        forceMount
                                        onSelect={() => go(`/${company.code}/products/${product.value}`)}
                                    >
                                        <PackageIcon />
                                        {product.label}
                                        {product.description && (
                                            <span className="text-muted-foreground">{product.description}</span>
                                        )}
                                    </CommandItem>
                                ))}
                            </CommandGroup>
                        )}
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
