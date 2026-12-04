import { Link } from '@inertiajs/react';

import { Button } from '@/components/ui/button';
import { AuthLayout } from '@/layouts/auth-layout';

export default function InvitationExpired({ companyName }: { companyName: string }) {
    return (
        <AuthLayout
            title="Invitation no longer valid"
            description={`This invitation to ${companyName} has expired or was already used. Ask an admin to send a new one.`}
        >
            <Button className="w-full" render={<Link href="/login" />}>
                Go to log in
            </Button>
        </AuthLayout>
    );
}
