import { router, usePage } from '@inertiajs/react';
import { Building2Icon, ContactRoundIcon, PackageIcon, SearchIcon } from 'lucide-react';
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
import { paletteFilter, recordHref, recordValue } from '@/lib/command-palette';
import { apps, dashboard, switchCompanyHref, visibleApps } from '@/lib/navigation';
import type { SharedProps } from '@/types';

const RECORD_LIMIT = 5;

/** ⌘K / Ctrl+K: jump to any page in the user's menu, open a product or contact, or switch company. */
export function CommandPalette() {
    const { props } = usePage<SharedProps>();
    const companies = props.companies ?? [];
    const company = useCurrentCompany();
    const can = useCan();
    const [open, setOpen] = useState(false);
    const [shortcut, setShortcut] = useState('Ctrl K');
    const [query, setQuery] = useState('');
    const searching = open && company !== null && query.trim().length >= 2;
    const searchProducts = searching && can('products:view');
    const searchContacts = searching && (can('customers:view') || can('suppliers:view'));
    const { results: productResults } = useRecordSearch(
        company ? `/${company.code}/products/search` : undefined,
        query,
        searchProducts,
    );
    const { results: contactResults } = useRecordSearch(
        company ? `/${company.code}/contacts/search` : undefined,
        query,
        searchContacts,
    );
    const products = searchProducts ? productResults.slice(0, RECORD_LIMIT) : [];
    const contacts = searchContacts ? contactResults.slice(0, RECORD_LIMIT) : [];

    useEffect(() => {
        if (/Mac|iPhone|iPad/.test(navigator.platform)) {
            setShortcut('⌘K');
        }

        const onKeyDown = (event: KeyboardEvent) => {
            if (event.key.toLowerCase() === 'k' && (event.metaKey || event.ctrlKey)) {
                event.preventDefault();
                // A confirm or the unsaved-changes dialog is asking: answer it first.
                if (document.querySelector('[role="alertdialog"]')) return;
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
                description="Go to a page, open a product or contact, or switch company"
            >
                <Command filter={paletteFilter}>
                    <CommandInput
                        placeholder="Go to a page, product, contact or company…"
                        value={query}
                        onValueChange={setQuery}
                    />
                    <CommandList>
                        {/* cmdk doesn't count the server's results (forceMount), so it would show this beside them. */}
                        {products.length + contacts.length === 0 && <CommandEmpty>Nothing matches</CommandEmpty>}
                        {products.length > 0 && (
                            <CommandGroup heading="Products" forceMount>
                                {products.map((product) => (
                                    <CommandItem
                                        key={product.value}
                                        value={recordValue('product', product.value)}
                                        forceMount
                                        onSelect={() => go(recordHref(company.code, 'product', product.value))}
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
                        {contacts.length > 0 && (
                            <CommandGroup heading="Contacts" forceMount>
                                {contacts.map((contact) => (
                                    <CommandItem
                                        key={contact.value}
                                        value={recordValue('contact', contact.value)}
                                        forceMount
                                        onSelect={() => go(recordHref(company.code, 'contact', contact.value))}
                                    >
                                        <ContactRoundIcon />
                                        {contact.label}
                                        {contact.description && (
                                            <span className="text-muted-foreground">{contact.description}</span>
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
