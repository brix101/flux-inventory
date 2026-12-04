import { usePage } from '@inertiajs/react';

import type { SharedProps } from '@/types';

/** Whether the user has a permission in the current company. Only hides UI; the server checks every action. */
export function useCan() {
    const { auth } = usePage<SharedProps>().props;

    return (permission: string) => auth.permissions.includes(permission);
}
