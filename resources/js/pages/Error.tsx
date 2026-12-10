import { Head, Link } from '@inertiajs/react';
import { ArrowLeftIcon, LayoutDashboardIcon } from 'lucide-react';

import { Providers } from '@/components/providers';
import { Button } from '@/components/ui/button';
import { useCurrentCompany } from '@/hooks/use-company';

interface Props {
    error: {
        status: number;
        message: string;
    };
}

const explanations: Record<number, { title: string; description: string }> = {
    403: {
        title: 'No access',
        description: "You don't have access to this page. Ask an administrator if you need it.",
    },
    404: { title: 'Page not found', description: 'This page or record does not exist, or it was removed.' },
    419: { title: 'Page expired', description: 'The page was open too long. Go back, reload it and try again.' },
    500: {
        title: 'Something went wrong',
        description: 'An error on our side stopped this page. Try again in a moment.',
    },
    503: { title: 'Down for maintenance', description: 'Flux is being updated. Try again in a few minutes.' },
};

/** One page for every error status. Shared props may be missing here, so nothing below needs them. */
export default function Error({ error }: Props) {
    const company = useCurrentCompany();
    const dashboardHref = company ? `/${company.code}/dashboard` : '/';
    const explanation = explanations[error.status] ?? { title: 'Something went wrong', description: error.message };

    return (
        <Providers>
            <Head title={explanation.title} />
            <div className="flex min-h-svh items-center justify-center bg-background px-6 text-foreground">
                <main className="flex max-w-md flex-col items-center gap-4 text-center">
                    <p className="text-sm font-medium text-muted-foreground tabular-nums">Error {error.status}</p>
                    <h1 className="text-2xl font-semibold">{explanation.title}</h1>
                    <p className="text-sm text-muted-foreground">{explanation.description}</p>
                    <div className="flex gap-2">
                        <Button variant="outline" onClick={() => window.history.back()}>
                            <ArrowLeftIcon /> Back
                        </Button>
                        <Button render={<Link href={dashboardHref} />} nativeButton={false}>
                            <LayoutDashboardIcon /> Go to dashboard
                        </Button>
                    </div>
                </main>
            </div>
        </Providers>
    );
}
