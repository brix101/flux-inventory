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
}

export interface SharedProps {
    name: string;
    status: string | null;
    auth: { user: SharedUser | null };
    companies: SharedCompany[];
    currentCompanyId: number | null;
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
