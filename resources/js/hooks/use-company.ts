import { usePage } from '@inertiajs/react';

import type { SharedCompany, SharedProps } from '@/types';

/** The shared company the page marks as current, or `null` (a guest, a page outside any company, a missing prop). */
export function currentCompanyOf(
    props: Partial<Pick<SharedProps, 'companies' | 'currentCompanyId'>>,
): SharedCompany | null {
    return props.companies?.find((company) => company.id === props.currentCompanyId) ?? null;
}

/** The company in the URL, or `null` outside company pages. Works on error pages, where shared props may be missing. */
export function useCurrentCompany(): SharedCompany | null {
    return currentCompanyOf(usePage<Partial<SharedProps>>().props);
}

/** The company in the URL, with the currency and timezone to format money and dates in. Only for company pages. */
export function useCompany(): SharedCompany {
    const company = useCurrentCompany();

    if (!company) {
        throw new Error('useCompany() is only available on company pages.');
    }

    return company;
}
