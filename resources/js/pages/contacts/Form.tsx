import { useForm, usePage } from '@inertiajs/react';
import { ArchiveIcon, ArchiveRestoreIcon, EyeIcon, EyeOffIcon, GlobeIcon, LockIcon, UserCheckIcon } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { toast } from 'sonner';

import { useConfirm, type Confirm } from '@/components/confirm-dialog';
import { HistoryPanel } from '@/components/history-panel';
import { AskToCheckDialog } from '@/components/record/ask-to-check-dialog';
import { RecordHeader } from '@/components/record/record-header';
import { RecordMenu, confirmThenToggle, type RecordMenuItem } from '@/components/record/record-menu';
import { RecordPager, useBackToList } from '@/components/record/record-pager';
import { RECORD_CARD, RECORD_CARD_HEADER, RecordPage } from '@/components/record/record-page';
import { RecordTabs, useRecordTabs } from '@/components/record/record-tabs';
import { EnterSubmits, SaveActions, UnsavedBadge } from '@/components/record/save-actions';
import { Badge } from '@/components/ui/badge';
import { DecimalInput } from '@/components/fields/decimal-input';
import { RecordPicker, type RecordOption } from '@/components/fields/record-picker';
import { Card, CardContent, CardDescription, CardHeader } from '@/components/ui/card';
import { Checkbox } from '@/components/ui/checkbox';
import { Field, FieldDescription, FieldError, FieldLabel, FieldLegend, FieldSet } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { Textarea } from '@/components/ui/textarea';
import { useRecordSave } from '@/hooks/use-record-save';
import { useSaveShortcut } from '@/hooks/use-save-shortcut';
import { AppLayout } from '@/layouts/app-layout';
import {
    notAppliedNote,
    pricelistPickerOptions,
    shownSettingsFields,
    unshownError,
    withoutHiddenPricelist,
} from '@/lib/customer-pricelist';
import { joinNames, sharedDetailsText } from '@/lib/product-cards';
import { changedFields, keepEdits, submitPart, type SaveResult } from '@/lib/record-save';
import { changedAmong, fieldsExcept, hasFieldErrors } from '@/lib/record-tabs';
import type { Company, HistoryEntry, SharedProps } from '@/types';
import type { ChosenPricelist, PartnerAbilities, PartnerDetail, PartnerRole, PartnerSettings } from '@/types/contacts';
import type { Note } from '@/types/notes';
import type { PricelistOption } from '@/types/pricelists';

interface Props {
    company: Company;
    partner: PartnerDetail | null;
    settings: PartnerSettings | null;
    /** The pricelists the user may give this customer here (none without `customers:edit`). */
    pricelistOptions: PricelistOption[];
    can: PartnerAbilities;
    /** New-contact page only: the role `?role=` preselects, when the user may create it. */
    role?: PartnerRole | null;
    history?: HistoryEntry[];
    /** This company's notes on the contact (deferred with the history). */
    notes?: Note[];
}

interface PartnerData {
    name: string;
    email: string;
    phone: string;
    address: string;
    description: string;
    is_customer: boolean;
    is_supplier: boolean;
    owner_company_id: number | null;
}

/** This company's settings as the card edits them: days as text, `''` for due at once. */
interface SettingsData {
    customer_payment_days: string;
    supplier_payment_days: string;
    notes: string;
    /** `null`: the company's own prices. */
    pricelist_id: number | null;
}

/** The shared fields on top of the page, above the tabs; the rest are in General information. */
const SHEET_FIELDS = ['name', 'is_customer', 'is_supplier', 'email', 'phone'] as const;

const ROLES: { role: PartnerRole; field: 'is_customer' | 'is_supplier'; label: string; hint: string }[] = [
    { role: 'customer', field: 'is_customer', label: 'Customer', hint: 'You sell to them.' },
    { role: 'supplier', field: 'is_supplier', label: 'Supplier', hint: 'You buy from them.' },
];

/** "Beta Supply also uses this contact.", for the confirm before a change every company sees. */
function usedByText(usedBy: PartnerDetail['usedBy']) {
    return `${joinNames(usedBy.map((company) => company.name))} also ${usedBy.length > 1 ? 'use' : 'uses'} this contact.`;
}

function formData(partner: PartnerDetail | null, role: PartnerRole | null): PartnerData {
    return {
        name: partner?.name ?? '',
        email: partner?.email ?? '',
        phone: partner?.phone ?? '',
        address: partner?.address ?? '',
        description: partner?.description ?? '',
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
        pricelist_id: settings?.pricelist?.id ?? null,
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
    const { company, partner } = props;
    const base = `/${company.code}/contacts`;
    const title = partner ? partner.name : 'New contact';
    const listHref = useBackToList(base);

    return (
        <AppLayout title={title} breadcrumbs={[{ label: title }]} listHref={listHref}>
            {/* A new form state per contact: after creating, the page opens on the saved contact. */}
            <ContactRecord key={partner?.id ?? 'new'} {...props} base={base} title={title} />
        </AppLayout>
    );
}

function ContactRecord(props: Props & { base: string; title: string }) {
    const { company, partner, settings, can, base, title } = props;
    const confirm = useConfirm();
    const [asking, setAsking] = useState(false);
    const form = useForm<PartnerData>(formData(partner, startingRole(props)));
    // The shared details as last loaded or saved (the form's defaults), for the General
    // information tab's unsaved marker.
    const [savedContact, setSavedContact] = useState(form.data);
    const settingsForm = useForm<SettingsData>(settingsData(settings));
    // What the settings form was built from or last given by the server (its defaults): the
    // settings save sends only the fields that differ from it, so a field the user didn't touch
    // never overwrites what's stored.
    const settingsBaseline = useRef(settingsData(settings));
    // The fields the card shows now, for the settings save's errors: a save that started before the
    // contact lost a role still reads the latest.
    const shownSettings = useRef(shownSettingsFields(partner));
    useEffect(() => {
        shownSettings.current = shownSettingsFields(partner);
    }, [partner]);

    // A role given back brings back the terms kept for it: every field the user hasn't touched takes
    // the server's value, even while they edit another one (notes). A role taken away drops the
    // pricelist edit the card now hides.
    const resyncSettings = (saved: PartnerSettings | null, isCustomer: boolean) => {
        const latest = settingsData(saved);
        const baseline = settingsBaseline.current;
        settingsForm.setData((current) =>
            withoutHiddenPricelist(keepEdits(current, baseline, latest), latest, isCustomer),
        );
        settingsForm.setDefaults(latest);
        settingsBaseline.current = latest;
    };

    const saveContact = async (): Promise<SaveResult> => {
        if (!partner) {
            return submitPart((options) => form.post(base, options), { onSuccess: () => form.setDefaults() }, form);
        }
        if (partner.usedBy.length > 0) {
            const confirmed = await confirm({
                title: `Change ${partner.name} for every company?`,
                description: usedByText(partner.usedBy),
                confirmLabel: 'Save for every company',
            });
            if (!confirmed) return 'cancelled';
        }
        let sent = form.data;
        form.transform((data) => {
            sent = data;
            return data;
        });
        return submitPart(
            (options) => form.put(`${base}/${partner.id}`, options),
            {
                preserveScroll: true,
                // The server tidies what was typed (a lowercase email, blanks cleared): start again from
                // it, keeping anything typed while it saved.
                onSuccess: (page) => {
                    const props = page.props as unknown as Props;
                    const saved = formData(props.partner, null);
                    form.setData((current) => keepEdits(current, sent, saved));
                    form.setDefaults(saved);
                    setSavedContact(saved);
                    resyncSettings(props.settings, !!props.partner?.isCustomer);
                },
            },
            form,
        );
    };

    const saveSettings = (): Promise<SaveResult> => {
        if (!partner) return Promise.resolve('cancelled');
        // Only what changed: a field left out keeps what's stored, such as the terms of a role the
        // contact doesn't have now (the card hides them, so its form may not hold them).
        let sent = settingsForm.data;
        settingsForm.transform((data) => {
            sent = data;
            return changedFields(data, settingsBaseline.current);
        });
        return submitPart(
            (options) => settingsForm.put(`${base}/${partner.id}/settings`, options),
            {
                preserveScroll: true,
                // The contact form is on the same page, so these errors come back under their own name.
                errorBag: 'settings',
                // Field errors show on the card; a refusal (403) or an error on a field the card hides
                // now shows as a toast.
                onError: (errors) => {
                    const message = unshownError(errors, shownSettings.current);
                    if (message) toast.error(message);
                },
                // The server tidies what was typed (notes trimmed): start again from what it saved.
                onSuccess: (page) => {
                    const saved = settingsData((page.props as unknown as Props).settings);
                    settingsForm.setData((current) => keepEdits(current, sent, saved));
                    settingsForm.setDefaults(saved);
                    settingsBaseline.current = saved;
                },
            },
            settingsForm,
        );
    };

    const contactEditable = partner ? can.editShared : true;
    const settingsEditable = !!partner && !!settings && (can.editCustomerTerms || can.editSupplierTerms);
    const record = useRecordSave(
        [
            { form, editable: contactEditable, always: !partner, save: saveContact },
            { form: settingsForm, editable: settingsEditable, save: saveSettings },
        ],
        // After a Save that came back with errors (the header's or the leave dialog's), the first part with them opens.
        { afterSave: () => tabs.saved() },
    );
    const showsSettings = !!partner && !!settings;
    // The name, roles, email and phone sit above the tabs: their errors open no tab.
    const generalFields = fieldsExcept(form.data, SHEET_FIELDS);
    const generalInvalid = hasFieldErrors(form.errors, generalFields);
    const settingsInvalid = hasFieldErrors(settingsForm.errors, Object.keys(settingsForm.data));
    const tabs = useRecordTabs([
        { value: 'general', invalid: generalInvalid },
        ...(showsSettings ? [{ value: 'settings', invalid: settingsInvalid }] : []),
    ]);
    const save = () => void record.save();
    useSaveShortcut(save, record.dirty && !record.running);

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        save();
    };

    return (
        <RecordPage
            header={
                <RecordHeader
                    title={title}
                    description={partner && <ContactStatus partner={partner} settings={settings} company={company} />}
                    actions={
                        <>
                            {(contactEditable || settingsEditable) && (
                                <SaveActions
                                    isNew={!partner}
                                    dirty={record.dirty}
                                    running={record.running}
                                    onSave={save}
                                    onDiscard={record.discard}
                                />
                            )}
                            {partner && (
                                <RecordMenu
                                    disabled={record.running}
                                    items={[
                                        {
                                            key: 'ask-to-check',
                                            label: 'Ask to check',
                                            icon: UserCheckIcon,
                                            onSelect: () => setAsking(true),
                                        },
                                        can.hide &&
                                            settings &&
                                            hideItem(confirm, `${base}/${partner.id}/company-archive`, {
                                                partner,
                                                settings,
                                                company,
                                            }),
                                        can.editShared &&
                                            archiveItem(confirm, `${base}/${partner.id}/archive`, partner),
                                    ]}
                                />
                            )}
                            {partner && (
                                <AskToCheckDialog
                                    type="partner"
                                    id={partner.id}
                                    label={partner.name}
                                    noun="contact"
                                    open={asking}
                                    onOpenChange={setAsking}
                                />
                            )}
                        </>
                    }
                    pager={partner && <RecordPager path={base} />}
                />
            }
            aside={
                partner && (
                    <HistoryPanel
                        history={props.history}
                        notes={props.notes}
                        notesOn={{ type: 'partner', id: partner.id }}
                        timeZone={company.timezone}
                        saving={record.running}
                    />
                )
            }
        >
            <Card className={RECORD_CARD}>
                <ContactSheet
                    {...props}
                    form={form}
                    editable={contactEditable}
                    locked={record.running}
                    onSubmit={submit}
                />
                <CardContent className="border-t pt-(--card-spacing)">
                    <RecordTabs
                        value={tabs.value}
                        onValueChange={tabs.onValueChange}
                        tabs={[
                            {
                                value: 'general',
                                label: 'General information',
                                dirty: changedAmong(form.data, savedContact, generalFields),
                                invalid: generalInvalid,
                                content: (
                                    <ContactGeneral
                                        {...props}
                                        form={form}
                                        editable={contactEditable}
                                        locked={record.running}
                                        onSubmit={submit}
                                    />
                                ),
                            },
                            ...(partner && settings
                                ? [
                                      {
                                          value: 'settings',
                                          label: `${company.name} settings`,
                                          dirty: settingsForm.isDirty,
                                          invalid: settingsInvalid,
                                          content: (
                                              <SettingsPanel
                                                  {...props}
                                                  partner={partner}
                                                  form={settingsForm}
                                                  editable={settingsEditable}
                                                  locked={record.running}
                                                  onSubmit={submit}
                                              />
                                          ),
                                      },
                                  ]
                                : []),
                        ]}
                    />
                </CardContent>
            </Card>
        </RecordPage>
    );
}

type ContactFormHandle = ReturnType<typeof useForm<PartnerData>>;
type SettingsFormHandle = ReturnType<typeof useForm<SettingsData>>;

function ContactSheet({
    company,
    partner,
    can,
    form,
    editable,
    locked,
    onSubmit,
}: Props & {
    form: ContactFormHandle;
    editable: boolean;
    /** Off while the page saves, so nothing typed meanwhile is lost or marked saved. */
    locked: boolean;
    onSubmit: (event: React.FormEvent) => void;
}) {
    // On a contact, changing a role needs the permission to add that kind of contact.
    const lockedRoles = ROLES.filter(({ role }) => !can.create[role]);

    return (
        <>
            <CardHeader className={RECORD_CARD_HEADER}>
                <div className="flex flex-wrap items-center gap-2">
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
                    <UnsavedBadge show={form.isDirty} />
                </div>
                <CardDescription>
                    {partner
                        ? `Owned by ${partner.ownerCompany.name}. ${sharedDetailsText(partner.usedBy)}`
                        : `Every company shares these details. ${company.name} will own the contact.`}
                </CardDescription>
            </CardHeader>
            <form onSubmit={onSubmit}>
                <fieldset disabled={!editable || locked} className="contents">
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
                        </div>
                    </CardContent>
                    <EnterSubmits />
                </fieldset>
            </form>
        </>
    );
}

function ContactGeneral({
    partner,
    can,
    form,
    editable,
    locked,
    onSubmit,
}: Props & {
    form: ContactFormHandle;
    editable: boolean;
    /** Off while the page saves, so nothing typed meanwhile is lost or marked saved. */
    locked: boolean;
    onSubmit: (event: React.FormEvent) => void;
}) {
    return (
        <form onSubmit={onSubmit}>
            <fieldset disabled={!editable || locked} className="contents">
                <div className="flex flex-col gap-6">
                    {partner && can.changeOwner && (
                        <div className="grid gap-4 md:grid-cols-2">
                            <OwnerField partner={partner} form={form} />
                        </div>
                    )}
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
                    <Field data-invalid={!!form.errors.description}>
                        <FieldLabel htmlFor="description">Description</FieldLabel>
                        <Textarea
                            id="description"
                            value={form.data.description}
                            onChange={(event) => form.setData('description', event.target.value)}
                            aria-invalid={!!form.errors.description || undefined}
                            maxLength={2000}
                            rows={3}
                        />
                        <FieldDescription>Every company sees this.</FieldDescription>
                        <FieldError>{form.errors.description}</FieldError>
                    </Field>
                </div>
                <EnterSubmits />
            </fieldset>
        </form>
    );
}

/** When the terms start counting, and who may change them when the user can't. */
function termsHint(after: string, editable: boolean, role: string) {
    const hint = `Days after ${after}, up to 365. Empty: due at once.`;
    return editable ? hint : `${hint} Only users who may edit ${role} change it.`;
}

function SettingsPanel({
    company,
    partner,
    settings,
    pricelistOptions,
    can,
    form,
    editable,
    locked,
    onSubmit,
}: Props & {
    partner: PartnerDetail;
    form: SettingsFormHandle;
    editable: boolean;
    /** Off while the page saves, so nothing typed meanwhile is lost or marked saved. */
    locked: boolean;
    onSubmit: (event: React.FormEvent) => void;
}) {
    return (
        <div className="flex flex-col gap-6">
            <div className="flex flex-col gap-1.5">
                <div className="flex flex-wrap items-center gap-2">
                    <Badge variant="outline">{company.name} only</Badge>
                    {!editable && (
                        <Badge variant="outline">
                            <LockIcon data-icon="inline-start" />
                            View only
                        </Badge>
                    )}
                    <UnsavedBadge show={form.isDirty} />
                </div>
                <p className="text-sm text-muted-foreground">
                    {partner.isCustomer ? 'Payment terms, pricelist' : 'Payment terms'} and notes for {company.name}.
                    Other companies keep their own.
                </p>
            </div>
            <form onSubmit={onSubmit}>
                <fieldset disabled={!editable || locked} className="contents">
                    <div className="flex flex-col gap-6">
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
                                {partner.isCustomer && (
                                    <PricelistField
                                        company={company}
                                        chosen={settings?.pricelist ?? null}
                                        options={pricelistPickerOptions(
                                            pricelistOptions,
                                            settings?.pricelist ?? null,
                                            company.currency,
                                        )}
                                        editable={can.editCustomerTerms}
                                        locked={locked}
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
                    </div>
                    <EnterSubmits />
                </fieldset>
            </form>
        </div>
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

function PricelistField({
    company,
    chosen,
    options,
    editable,
    locked,
    form,
}: {
    company: Company;
    /** The stored pricelist, as last loaded or saved. */
    chosen: ChosenPricelist | null;
    options: RecordOption[];
    editable: boolean;
    /** A disabled fieldset doesn't reach the picker: it locks on its own while the page saves. */
    locked: boolean;
    form: SettingsFormHandle;
}) {
    // Said while the form still holds a stored pricelist the price lookup skips, even when disabled.
    const note =
        chosen && form.data.pricelist_id === chosen.id ? notAppliedNote(chosen, company.name, company.currency) : null;
    const hint = note ?? `Sale prices for this customer in ${company.name}.`;
    return (
        <Field data-invalid={!!form.errors.pricelist_id}>
            <FieldLabel htmlFor="pricelist_id">Pricelist</FieldLabel>
            <RecordPicker
                id="pricelist_id"
                options={options}
                value={form.data.pricelist_id}
                onChange={(value) => form.setData('pricelist_id', value)}
                placeholder={`${company.name}'s own prices`}
                emptyText={`No active pricelists in ${company.currency}.`}
                disabled={!editable || locked}
                invalid={!!form.errors.pricelist_id}
            />
            <FieldDescription>
                {editable ? hint : `${hint} Only users who may edit customers change it.`}
            </FieldDescription>
            <FieldError>{form.errors.pricelist_id}</FieldError>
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

/** Archive or Restore for every company, in the record menu. */
function archiveItem(confirm: Confirm, url: string, partner: PartnerDetail): RecordMenuItem {
    const usedBy = partner.usedBy.length > 0 ? `${usedByText(partner.usedBy)} ` : '';
    return {
        key: 'archive',
        label: partner.active ? 'Archive' : 'Restore',
        icon: partner.active ? ArchiveIcon : ArchiveRestoreIcon,
        onSelect: confirmThenToggle(
            confirm,
            url,
            partner.active,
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
        ),
    };
}

/** Hide here or Show here, for this company only, in the record menu. */
function hideItem(
    confirm: Confirm,
    url: string,
    { partner, settings, company }: { partner: PartnerDetail; settings: PartnerSettings; company: Company },
): RecordMenuItem {
    return {
        key: 'hide',
        label: settings.active ? 'Hide here' : 'Show here',
        icon: settings.active ? EyeOffIcon : EyeIcon,
        onSelect: confirmThenToggle(
            confirm,
            url,
            settings.active,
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
        ),
    };
}
