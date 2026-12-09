/** Shared contacts: customers and suppliers every company sees (Sprint 9). */

import type { CompanyName } from '@/types/catalog';

export type PartnerRole = 'customer' | 'supplier';

/**
 * The details every company shares. `usedBy` lists the other active companies using the contact
 * (never this one), for the "also uses this contact" confirm.
 */
export interface PartnerDetail {
    id: number;
    name: string;
    email: string | null;
    phone: string | null;
    address: string | null;
    /** One note about the contact, the same for every company. */
    description: string | null;
    isCustomer: boolean;
    isSupplier: boolean;
    active: boolean;
    ownerCompany: CompanyName;
    usedBy: CompanyName[];
}

/**
 * This company's settings for a contact (the defaults when it has none yet). Payment terms are
 * whole days; `null` means due at once.
 */
export interface PartnerSettings {
    active: boolean;
    customerPaymentDays: number | null;
    supplierPaymentDays: number | null;
    notes: string | null;
}

/** What the user may do with contacts in this company. The server checks every one again. */
export interface PartnerAbilities {
    /** The roles the user may give a contact, or take away from one. */
    create: Record<PartnerRole, boolean>;
    /** Change the shared details, roles and Archive (`partners:edit`). */
    editShared: boolean;
    editCustomerTerms: boolean;
    editSupplierTerms: boolean;
    /** Hide here: the delete permission of every role the contact has. */
    hide: boolean;
    changeOwner: boolean;
}

/** A contact's status here: archived in every company, hidden in this one, or active. */
export type PartnerStatus = 'active' | 'hidden' | 'archived';

/** A row of the Contacts list. `owner` is the owning company's name. */
export interface PartnerRow {
    id: number;
    name: string;
    roles: PartnerRole[];
    email: string | null;
    phone: string | null;
    owner: string;
    status: PartnerStatus;
}
