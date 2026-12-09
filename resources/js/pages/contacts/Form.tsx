import { router, useForm, usePage } from '@inertiajs/react';
import { GlobeIcon, LockIcon } from 'lucide-react';
import { toast } from 'sonner';

import { useConfirm } from '@/components/confirm-dialog';
import { HistoryPanel } from '@/components/history-panel';
import { RecordHeader } from '@/components/record/record-header';
import { RecordPage } from '@/components/record/record-page';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { DecimalInput } from '@/components/fields/decimal-input';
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

/** This company's settings as the card edits them: days as text, `''` for due at once. */
interface SettingsData {
    customer_payment_days: string;
    supplier_payment_days: string;
    notes: string;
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

function settingsData(settings: PartnerSettings | null): SettingsData {
    return {
        customer_payment_days: settings?.customerPaymentDays?.toString() ?? '',
        supplier_payment_days: settings?.supplierPaymentDays?.toString() ?? '',
        notes: settings?.notes ?? '',
    };
}

/** The fields of `data` that differ from `stored`. */
function changedFields(data: SettingsData, stored: SettingsData): Partial<SettingsData> {
    return Object.fromEntries(
        Object.entries(data).filter(([field, value]) => value !== stored[field as keyof SettingsData]),
    );
}

/** The role a new contact starts with: the one asked for, else the only one the user may create. */
function startingRole({ role, can }: Props): PartnerRole | null {
    if (role) return role;
    if (can.create.customer && !can.create.supplier) return 'customer';
    if (can.create.supplier && !can.create.customer) return 'supplier';
    return null;
}

export default function ContactForm(props: Props) {
    const { company, partner, settings, can } = props;
    const base = `/${company.code}/contacts`;
    const title = partner ? partner.name : 'New contact';

    return (
        <AppLayout title={title} breadcrumbs={[{ label: title }]}>
            <RecordPage
                header={
                    <RecordHeader
                        title={title}
                        description={
                            partner && <ContactStatus partner={partner} settings={settings} company={company} />
                        }
                        actions={
                            partner && (
                                <>
                                    {can.hide && settings && (
                                        <HideToggle
                                            url={`${base}/${partner.id}/company-archive`}
                                            {...{ partner, settings, company }}
                                        />
                                    )}
                                    {can.editShared && (
                                        <ArchiveToggle url={`${base}/${partner.id}/archive`} partner={partner} />
                                    )}
                                </>
                            )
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
    const { partner, settings, can } = props;
    const form = useForm<PartnerData>(formData(partner, startingRole(props)));
    const settingsForm = useForm<SettingsData>(settingsData(settings));
    useUnsavedChanges(form.isDirty || settingsForm.isDirty);

    // A role given back brings back the terms kept for it: show them unless the card is being edited.
    const resyncSettings = (saved: PartnerSettings | null) => {
        if (settingsForm.isDirty) return;
        const data = settingsData(saved);
        settingsForm.setDefaults(data);
        settingsForm.setData(data);
    };

    return (
        <>
            <ContactCard {...props} form={form} editable={partner ? can.editShared : true} onSaved={resyncSettings} />
            {partner && settings && <SettingsCard {...props} partner={partner} form={settingsForm} />}
        </>
    );
}

type ContactFormHandle = ReturnType<typeof useForm<PartnerData>>;
type SettingsFormHandle = ReturnType<typeof useForm<SettingsData>>;

function ContactCard({
    company,
    partner,
    can,
    base,
    form,
    editable,
    onSaved,
}: Props & {
    base: string;
    form: ContactFormHandle;
    editable: boolean;
    onSaved: (settings: PartnerSettings | null) => void;
}) {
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
                const props = page.props as unknown as Props;
                const saved = formData(props.partner, null);
                form.setDefaults(saved);
                form.setData(saved);
                onSaved(props.settings);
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

/** When the terms start counting, and who may change them when the user can't. */
function termsHint(after: string, editable: boolean, role: string) {
    const hint = `Days after ${after}, up to 365. Empty: due at once.`;
    return editable ? hint : `${hint} Only users who may edit ${role} change it.`;
}

function SettingsCard({
    company,
    partner,
    settings,
    can,
    base,
    form,
}: Props & { partner: PartnerDetail; base: string; form: SettingsFormHandle }) {
    const editable = can.editCustomerTerms || can.editSupplierTerms;

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        // Only what changed: a field left out keeps what's stored, such as the terms of a role the
        // contact doesn't have now (the card hides them, so its form may not hold them).
        const stored = settingsData(settings);
        form.transform((data) => changedFields(data, stored));
        form.put(`${base}/${partner.id}/settings`, {
            preserveScroll: true,
            // The contact form is on the same page, so these errors come back under their own name.
            errorBag: 'settings',
            // Field errors show on the card; a refusal (403) has no field, so it shows as a toast.
            onError: (errors) => {
                if (!Object.keys(errors).some((field) => field in form.data)) showError(errors);
            },
            // The server tidies what was typed (notes trimmed): start again from what it saved.
            onSuccess: (page) => {
                const saved = settingsData((page.props as unknown as Props).settings);
                form.setDefaults(saved);
                form.setData(saved);
            },
        });
    };

    return (
        <Card className={ROOMY_CARD}>
            <CardHeader className={ROOMY_HEADER}>
                <CardTitle className="flex flex-wrap items-center gap-2">
                    {company.name} settings
                    <Badge variant="outline">{company.name} only</Badge>
                    {!editable && (
                        <Badge variant="outline">
                            <LockIcon data-icon="inline-start" />
                            View only
                        </Badge>
                    )}
                </CardTitle>
                <CardDescription>
                    Payment terms and notes for {company.name}. Other companies keep their own.
                </CardDescription>
            </CardHeader>
            <form onSubmit={submit}>
                <fieldset disabled={!editable} className="contents">
                    <CardContent className="flex flex-col gap-6">
                        {(partner.isCustomer || partner.isSupplier) && (
                            <div className="grid gap-4 md:grid-cols-2">
                                {partner.isCustomer && (
                                    <DaysField
                                        id="customer_payment_days"
                                        label="Customer payment terms"
                                        hint={termsHint(
                                            'a sales order is confirmed',
                                            can.editCustomerTerms,
                                            'customers',
                                        )}
                                        editable={can.editCustomerTerms}
                                        form={form}
                                    />
                                )}
                                {partner.isSupplier && (
                                    <DaysField
                                        id="supplier_payment_days"
                                        label="Supplier payment terms"
                                        hint={termsHint(
                                            'a purchase order is approved',
                                            can.editSupplierTerms,
                                            'suppliers',
                                        )}
                                        editable={can.editSupplierTerms}
                                        form={form}
                                    />
                                )}
                            </div>
                        )}
                        <Field data-invalid={!!form.errors.notes}>
                            <FieldLabel htmlFor="settings_notes">Notes</FieldLabel>
                            <Textarea
                                id="settings_notes"
                                value={form.data.notes}
                                onChange={(event) => form.setData('notes', event.target.value)}
                                aria-invalid={!!form.errors.notes || undefined}
                                maxLength={2000}
                                rows={3}
                            />
                            <FieldDescription>Only {company.name} sees these.</FieldDescription>
                            <FieldError>{form.errors.notes}</FieldError>
                        </Field>
                    </CardContent>
                </fieldset>
                {editable && (
                    <CardFooter className={ROOMY_FOOTER}>
                        <Button type="submit" disabled={form.processing || !form.isDirty}>
                            Save {company.name} settings
                        </Button>
                    </CardFooter>
                )}
            </form>
        </Card>
    );
}

function DaysField({
    id,
    label,
    hint,
    editable,
    form,
}: {
    id: 'customer_payment_days' | 'supplier_payment_days';
    label: string;
    hint: string;
    editable: boolean;
    form: SettingsFormHandle;
}) {
    return (
        <Field data-invalid={!!form.errors[id]}>
            <FieldLabel htmlFor={id}>{label}</FieldLabel>
            <DecimalInput
                id={id}
                scale={0}
                maxLength={3}
                after="days"
                value={form.data[id]}
                onChange={(value) => form.setData(id, value)}
                aria-invalid={!!form.errors[id] || undefined}
                placeholder="Due at once"
                readOnly={!editable}
            />
            <FieldDescription>{hint}</FieldDescription>
            <FieldError>{form.errors[id]}</FieldError>
        </Field>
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

function ContactStatus({
    partner,
    settings,
    company,
}: {
    partner: PartnerDetail;
    settings: PartnerSettings | null;
    company: Company;
}) {
    return (
        <span className="flex flex-wrap items-center gap-2">
            {partner.isCustomer && <Badge variant="secondary">Customer</Badge>}
            {partner.isSupplier && <Badge variant="secondary">Supplier</Badge>}
            {!partner.active && <Badge variant="outline">Archived in every company</Badge>}
            {settings && !settings.active && <Badge variant="outline">Hidden in {company.name}</Badge>}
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

function HideToggle({
    url,
    partner,
    settings,
    company,
}: {
    url: string;
    partner: PartnerDetail;
    settings: PartnerSettings;
    company: Company;
}) {
    const confirm = useConfirm();

    const toggle = async () => {
        const confirmed = await confirm(
            settings.active
                ? {
                      title: `Hide ${partner.name} in ${company.name}?`,
                      description:
                          'It leaves this company’s contact lists, search and pickers only. Other companies still see it, and it still opens here.',
                      confirmLabel: 'Hide here',
                  }
                : {
                      title: `Show ${partner.name} in ${company.name} again?`,
                      description: 'It comes back in this company’s contact lists, search and pickers.',
                      confirmLabel: 'Show here',
                  },
        );
        if (!confirmed) return;
        const options = { preserveScroll: true, onError: showError };
        if (settings.active) {
            router.post(url, {}, options);
        } else {
            router.delete(url, options);
        }
    };

    return (
        <Button type="button" variant="outline" onClick={toggle}>
            {settings.active ? 'Hide here' : 'Show here'}
        </Button>
    );
}
