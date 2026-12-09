import { createContext, useCallback, useContext, useRef, useState, type ReactNode } from 'react';

import {
    AlertDialog,
    AlertDialogAction,
    AlertDialogCancel,
    AlertDialogContent,
    AlertDialogDescription,
    AlertDialogFooter,
    AlertDialogHeader,
    AlertDialogTitle,
} from '@/components/ui/alert-dialog';

export interface ConfirmOptions {
    title: string;
    description?: ReactNode;
    confirmLabel: string;
    /** Shows the confirm button in red, for deleting or removing. */
    destructive?: boolean;
}

export type Confirm = (options: ConfirmOptions) => Promise<boolean>;

const ConfirmContext = createContext<Confirm | null>(null);

/** Mounted once in `Providers`; pages ask with `useConfirm()`. */
export function ConfirmProvider({ children }: { children: ReactNode }) {
    const [options, setOptions] = useState<ConfirmOptions | null>(null);
    const [open, setOpen] = useState(false);
    const resolver = useRef<((confirmed: boolean) => void) | null>(null);

    const settle = (confirmed: boolean) => {
        resolver.current?.(confirmed);
        resolver.current = null;
        setOpen(false);
    };

    const confirm = useCallback<Confirm>((next) => {
        resolver.current?.(false);
        setOptions(next);
        setOpen(true);

        return new Promise<boolean>((resolve) => {
            resolver.current = resolve;
        });
    }, []);

    return (
        <ConfirmContext.Provider value={confirm}>
            {children}
            <AlertDialog open={open} onOpenChange={(next) => !next && settle(false)}>
                <AlertDialogContent>
                    <AlertDialogHeader>
                        <AlertDialogTitle>{options?.title}</AlertDialogTitle>
                        {options?.description && <AlertDialogDescription>{options.description}</AlertDialogDescription>}
                    </AlertDialogHeader>
                    <AlertDialogFooter>
                        <AlertDialogCancel>Cancel</AlertDialogCancel>
                        <AlertDialogAction
                            variant={options?.destructive ? 'destructive' : 'default'}
                            onClick={() => settle(true)}
                        >
                            {options?.confirmLabel}
                        </AlertDialogAction>
                    </AlertDialogFooter>
                </AlertDialogContent>
            </AlertDialog>
        </ConfirmContext.Provider>
    );
}

/**
 * Asks before a destructive action: `if (await confirm({ title: 'Delete group?', confirmLabel: 'Delete', destructive: true })) ..`.
 * Resolves `false` when the dialog is cancelled or dismissed.
 */
export function useConfirm(): Confirm {
    const confirm = useContext(ConfirmContext);

    if (!confirm) {
        throw new Error('useConfirm() needs the ConfirmProvider from Providers.');
    }

    return confirm;
}
