export interface SharedUser {
    id: number;
    name: string;
    email: string;
    is_super_admin: boolean;
}

export interface SharedCompany {
    id: number;
    name: string;
    code: string;
    currency: string;
    timezone: string;
}

/** The running server's Flux version (Cargo.toml's `version`). */
export interface SharedApp {
    version: string;
}

export interface SharedProps {
    name: string;
    app: SharedApp;
    status: string | null;
    auth: { user: SharedUser | null; permissions: string[] };
    companies: SharedCompany[];
    currentCompanyId: number | null;
    /** Unread notifications across every active company the user belongs to (0 for guests). */
    unreadNotifications: number;
    [key: string]: unknown;
}

export interface Company {
    id: number;
    name: string;
    code: string;
    currency: string;
    timezone: string;
    is_active: boolean;
}

export interface GroupSummary {
    id: number;
    name: string;
    fullName: string;
    app: string | null;
    level: number;
    isDefault: boolean;
}

export interface AppOption {
    key: string;
    label: string;
}

export interface PermissionOption {
    name: string;
    label: string;
    app: string;
}

export interface Person {
    id: number;
    name: string;
    email: string;
}

export interface FieldChange {
    field: string;
    old: string | null;
    new: string | null;
}

export interface HistoryEntry {
    id: number;
    event: string;
    userName: string;
    recordType: string;
    recordLabel: string;
    changes: FieldChange[];
    createdAt: string;
}
