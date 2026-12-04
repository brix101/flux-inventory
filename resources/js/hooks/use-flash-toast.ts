import { usePage } from '@inertiajs/react';
import { useEffect } from 'react';
import { toast } from 'sonner';

export function useFlashToast() {
    const { flash } = usePage();
    const message = (flash as Record<string, unknown> | undefined)?.toast;

    useEffect(() => {
        if (typeof message === 'string') {
            toast.success(message);
        }
    }, [message]);
}
