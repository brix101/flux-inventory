import { router, useForm, usePage } from '@inertiajs/react';
import { GlobeIcon, LockIcon } from 'lucide-react';
import { toast } from 'sonner';

import { useConfirm } from '@/components/confirm-dialog';
import { HistoryPanel } from '@/components/history-panel';
import { RecordHeader } from '@/components/record/record-header';
import { RecordPage } from '@/components/record/record-page';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle } from '@/components/ui/card';
import { Checkbox } from '@/components/ui/checkbox';
import { Field, FieldDescription, FieldError, FieldLabel, FieldLegend, FieldSet } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { Textarea } from '@/components/ui/textarea';
import { useUnsavedChanges } from '@/hooks/use-unsaved-changes';
import { AppLayout } from '@/layouts/app-layout';
import { joinNames, sharedDetailsText } from '@/lib/product-cards';
import type { Company, HistoryEntry, SharedProps } from '@/types';
import type { PartnerAbilities, PartnerDetail, PartnerRole, PartnerSettings } from '@/types/contacts';

interface Props {
    company: Company;
    partner: PartnerDetail | null;
    settings: PartnerSettings | null;
    can: PartnerAbilities;
    /** New-contact page only: the role `?role=` preselects, when the user may create it. */
    role?: PartnerRole | null;
    history?: HistoryEntry[];
}

interface PartnerData {
    name: string;
    tax_id: string;
    email: string;
    phone: string;
    address: string;
    is_customer: boolean;
    is_supplier: boolean;
    owner_company_id: number | null;
}

const ROLES: { role: PartnerRole; field: 'is_customer' | 'is_supplier'; label: string; hint: string }[] = [
    { role: 'customer', field: 'is_customer', label: 'Customer', hint: 'You sell to them.' },
    { role: 'supplier', field: 'is_supplier', label: 'Supplier', hint: 'You buy from them.' },
];

// The record cards get more room than the default card, as on the product page.
const ROOMY_CARD = '[--card-spacing:--spacing(6)]';
const ROOMY_HEADER = 'gap-1.5 border-b';
const ROOMY_FOOTER = 'justify-end px-6 py-4';

const showError = (errors: Record<string, string>) => toast.error(Object.values(errors)[0]);

/** "Beta Supply also uses this contact.", for the confirm before a change every company sees. */
function usedByText(usedBy: PartnerDetail['usedBy']) {
    return `${joinNames(usedBy.map((company) => company.name))} also ${usedBy.length > 1 ? 'use' : 'uses'} this contact.`;
}

function formData(partner: PartnerDetail | null, role: PartnerRole | null): PartnerData {
    return {
        name: partner?.name ?? '',
        tax_id: partner?.taxId ?? '',
        email: partner?.email ?? '',
        phone: partner?.phone ?? '',
        address: partner?.address ?? '',
        is_customer: partner ? partner.isCustomer : role === 'customer',
        is_supplier: partner ? partner.isSupplier : role === 'supplier',
        owner_company_id: partner?.ownerCompany.id ?? null,
    };
}

/** The role a new contact starts with: the one asked for, else the only one the user may create. */
function startingRole({ role, can }: Props): PartnerRole | null {
    if (role) return role;
    if (can.create.customer && !can.create.supplier) return 'customer';
    if (can.create.supplier && !can.create.customer) return 'supplier';
    return null;
}

export default function ContactForm(props: Props) {
    const { company, partner, can } = props;
    const base = `/${company.code}/contacts`;
    const title = partner ? partner.name : 'New contact';

    return (
        <AppLayout title={title} breadcrumbs={[{ label: title }]}>
            <RecordPage
                header={
                    <RecordHeader
                        title={title}
                        description={partner && <ContactStatus partner={partner} />}
                        actions={
                            partner &&
                            can.editShared && <ArchiveToggle url={`${base}/${partner.id}/archive`} partner={partner} />
                        }
                    />
                }
                aside={partner && <HistoryPanel history={props.history} timeZone={company.timezone} />}
            >
                {/* A new form state per contact: after creating, the page opens on the saved contact. */}
                <Cards key={partner?.id ?? 'new'} {...props} base={base} />
            </RecordPage>
        </AppLayout>
    );
}

function Cards(props: Props & { base: string }) {
    const { partner, can } = props;
    const form = useForm<PartnerData>(formData(partner, startingRole(props)));
    useUnsavedChanges(form.isDirty);

    return (
        <>
            <ContactCard {...props} form={form} editable={partner ? can.editShared : true} />
            {/* This company's settings card (terms, notes) comes below, with its own Save. */}
        </>
    );
}

type ContactFormHandle = ReturnType<typeof useForm<PartnerData>>;

function ContactCard({
    company,
    partner,
    can,
    base,
    form,
    editable,
}: Props & { base: string; form: ContactFormHandle; editable: boolean }) {
    const confirm = useConfirm();
    // On a contact, changing a role needs the permission to add that kind of contact.
    const lockedRoles = ROLES.filter(({ role }) => !can.create[role]);

    const submit = async (event: React.FormEvent) => {
        event.preventDefault();
        if (!partner) {
            form.post(base, { onSuccess: () => form.setDefaults() });
            return;
        }
        if (partner.usedBy.length > 0) {
            const confirmed = await confirm({
                title: `Change ${partner.name} for every company?`,
                description: usedByText(partner.usedBy),
                confirmLabel: 'Save for every company',
            });
            if (!confirmed) return;
        }
        form.put(`${base}/${partner.id}`, {
            preserveScroll: true,
            // The server tidies what was typed (a lowercase email, blanks cleared): start again from it.
            onSuccess: (page) => {
                const saved = formData((page.props as unknown as Props).partner, null);
                form.setDefaults(saved);
                form.setData(saved);
            },
        });
    };

    return (
        <Card className={ROOMY_CARD}>
            <CardHeader className={ROOMY_HEADER}>
                <CardTitle className="flex flex-wrap items-center gap-2">
                    Contact
                    <Badge variant="outline">
                        <GlobeIcon data-icon="inline-start" />
                        All companies
                    </Badge>
                    {!editable && (
                        <Badge variant="outline">
                            <LockIcon data-icon="inline-start" />
                            View only
                        </Badge>
                    )}
                </CardTitle>
                <CardDescription>
                    {partner
                        ? `Owned by ${partner.ownerCompany.name}. ${sharedDetailsText(partner.usedBy)}`
                        : `Every company shares these details. ${company.name} will own the contact.`}
                </CardDescription>
            </CardHeader>
            <form onSubmit={submit}>
                <fieldset disabled={!editable} className="contents">
                    <CardContent className="flex flex-col gap-6">
                        <Field data-invalid={!!form.errors.name}>
                            <FieldLabel htmlFor="name">Name</FieldLabel>
                            <Input
                                id="name"
                                value={form.data.name}
                                onChange={(event) => form.setData('name', event.target.value)}
                                aria-invalid={!!form.errors.name || undefined}
                                maxLength={255}
                                className="h-10 text-lg font-medium md:text-lg"
                                required
                            />
                            <FieldError>{form.errors.name}</FieldError>
                        </Field>
                        <FieldSet data-invalid={!!form.errors.is_customer}>
                            <FieldLegend variant="label">Role</FieldLegend>
                            <div className="flex flex-wrap gap-x-8 gap-y-3">
                                {ROLES.map(({ role, field, label, hint }) => (
                                    <Field key={role} orientation="horizontal" className="w-auto">
                                        <Checkbox
                                            id={field}
                                            checked={form.data[field]}
                                            onCheckedChange={(checked) => form.setData(field, checked === true)}
                                            disabled={!editable || !can.create[role]}
                                            aria-invalid={!!form.errors.is_customer || undefined}
                                        />
                                        <FieldLabel htmlFor={field} className="font-normal">
                                            {label}
                                            <span className="text-muted-foreground">{hint}</span>
                                        </FieldLabel>
                                    </Field>
                                ))}
                            </div>
                            {editable && lockedRoles.length > 0 && (
                                <FieldDescription>
                                    You may not {partner ? 'change' : 'give'} the{' '}
                                    {joinNames(lockedRoles.map(({ label }) => label))}{' '}
                                    {lockedRoles.length > 1 ? 'roles' : 'role'} here.
                                </FieldDescription>
                            )}
                            <FieldError>{form.errors.is_customer}</FieldError>
                        </FieldSet>
                        <div className="grid gap-4 md:grid-cols-2">
                            <Field data-invalid={!!form.errors.tax_id}>
                                <FieldLabel htmlFor="tax_id">Tax ID</FieldLabel>
                                <Input
                                    id="tax_id"
                                    value={form.data.tax_id}
                                    onChange={(event) => form.setData('tax_id', event.target.value)}
                                    aria-invalid={!!form.errors.tax_id || undefined}
                                    maxLength={32}
                                    className="font-mono"
                                />
                                <FieldDescription>Optional; no two contacts share one.</FieldDescription>
                                <FieldError>{form.errors.tax_id}</FieldError>
                            </Field>
                            <Field data-invalid={!!form.errors.email}>
                                <FieldLabel htmlFor="email">Email</FieldLabel>
                                <Input
                                    id="email"
                                    type="email"
                                    value={form.data.email}
                                    onChange={(event) => form.setData('email', event.target.value)}
                                    aria-invalid={!!form.errors.email || undefined}
                                    maxLength={255}
                                />
                                <FieldError>{form.errors.email}</FieldError>
                            </Field>
                            <Field data-invalid={!!form.errors.phone}>
                                <FieldLabel htmlFor="phone">Phone</FieldLabel>
                                <Input
                                    id="phone"
                                    type="tel"
                                    value={form.data.phone}
                                    onChange={(event) => form.setData('phone', event.target.value)}
                                    aria-invalid={!!form.errors.phone || undefined}
                                    maxLength={50}
                                />
                                <FieldError>{form.errors.phone}</FieldError>
                            </Field>
                            {partner && can.changeOwner && <OwnerField partner={partner} form={form} />}
                        </div>
                        <Field data-invalid={!!form.errors.address}>
                            <FieldLabel htmlFor="address">Address</FieldLabel>
                            <Textarea
                                id="address"
                                value={form.data.address}
                                onChange={(event) => form.setData('address', event.target.value)}
                                aria-invalid={!!form.errors.address || undefined}
                                maxLength={1000}
                                rows={3}
                            />
                            <FieldError>{form.errors.address}</FieldError>
                        </Field>
                    </CardContent>
                </fieldset>
                {editable && (
                    <CardFooter className={ROOMY_FOOTER}>
                        <Button type="submit" disabled={form.processing || (!!partner && !form.isDirty)}>
                            {partner ? 'Save contact' : 'Create contact'}
                        </Button>
                    </CardFooter>
                )}
            </form>
        </Card>
    );
}

function OwnerField({ partner, form }: { partner: PartnerDetail; form: ContactFormHandle }) {
    const { companies } = usePage<SharedProps>().props;
    // The owner may be a company that's no longer active, which the shared list leaves out.
    const options = companies.some((company) => company.id === partner.ownerCompany.id)
        ? companies
        : [partner.ownerCompany, ...companies];

    return (
        <Field data-invalid={!!form.errors.owner_company_id}>
            <FieldLabel htmlFor="owner_company_id">Owned by</FieldLabel>
            <NativeSelect
                id="owner_company_id"
                value={form.data.owner_company_id ?? partner.ownerCompany.id}
                onChange={(event) => form.setData('owner_company_id', Number(event.target.value))}
            >
                {options.map((company) => (
                    <NativeSelectOption key={company.id} value={company.id}>
                        {company.name}
                    </NativeSelectOption>
                ))}
            </NativeSelect>
            <FieldDescription>A label only: it grants nothing. Only super admins change it.</FieldDescription>
            <FieldError>{form.errors.owner_company_id}</FieldError>
        </Field>
    );
}

function ContactStatus({ partner }: { partner: PartnerDetail }) {
    return (
        <span className="flex flex-wrap items-center gap-2">
            {partner.isCustomer && <Badge variant="secondary">Customer</Badge>}
            {partner.isSupplier && <Badge variant="secondary">Supplier</Badge>}
            {!partner.active && <Badge variant="outline">Archived in every company</Badge>}
        </span>
    );
}

function ArchiveToggle({ url, partner }: { url: string; partner: PartnerDetail }) {
    const confirm = useConfirm();

    const toggle = async () => {
        const usedBy = partner.usedBy.length > 0 ? `${usedByText(partner.usedBy)} ` : '';
        const confirmed = await confirm(
            partner.active
                ? {
                      title: `Archive ${partner.name}?`,
                      description: `${usedBy}It leaves the contact lists and pickers of every company. It still opens and keeps its history, documents keep it, and you can restore it.`,
                      confirmLabel: 'Archive',
                      destructive: true,
                  }
                : {
                      title: `Restore ${partner.name}?`,
                      description: 'It comes back in the contact lists of every company that hasn’t hidden it.',
                      confirmLabel: 'Restore',
                  },
        );
        if (!confirmed) return;
        const options = { preserveScroll: true, onError: showError };
        if (partner.active) {
            router.post(url, {}, options);
        } else {
            router.delete(url, options);
        }
    };

    return (
        <Button type="button" variant="outline" onClick={toggle}>
            {partner.active ? 'Archive' : 'Restore'}
        </Button>
    );
}
