import { ThemeProvider } from 'next-themes';
import type { ReactNode } from 'react';

import { ConfirmProvider } from '@/components/confirm-dialog';
import { UnsavedChangesDialog } from '@/components/record/unsaved-changes-dialog';
import { TailwindIndicator } from '@/components/tailwind-indicator';
import { Toaster } from '@/components/ui/sonner';
import { TooltipProvider } from '@/components/ui/tooltip';

export function Providers({ children }: { children: ReactNode }) {
    return (
        <ThemeProvider attribute="class" defaultTheme="system" enableSystem disableTransitionOnChange>
            <TooltipProvider>
                <ConfirmProvider>
                    {children}
                    <UnsavedChangesDialog />
                    <Toaster />
                    <TailwindIndicator />
                </ConfirmProvider>
            </TooltipProvider>
        </ThemeProvider>
    );
}
