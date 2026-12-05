import { ThemeProvider } from 'next-themes';
import type { ReactNode } from 'react';

import { ConfirmProvider } from '@/components/confirm-dialog';
import { Toaster } from '@/components/ui/sonner';
import { TooltipProvider } from '@/components/ui/tooltip';

export function Providers({ children }: { children: ReactNode }) {
    return (
        <ThemeProvider attribute="class" defaultTheme="system" enableSystem disableTransitionOnChange>
            <TooltipProvider>
                <ConfirmProvider>
                    {children}
                    <Toaster />
                </ConfirmProvider>
            </TooltipProvider>
        </ThemeProvider>
    );
}
