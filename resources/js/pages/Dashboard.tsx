import { Card, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { AppLayout } from '@/layouts/app-layout';
import type { Company } from '@/types';

export default function Dashboard({ company }: { company: Company }) {
    return (
        <AppLayout title="Dashboard">
            <Card>
                <CardHeader>
                    <CardTitle>{company.name}</CardTitle>
                    <CardDescription>
                        Stock, purchasing and sales dashboards arrive in later sprints. Currency {company.currency},
                        timezone {company.timezone}.
                    </CardDescription>
                </CardHeader>
            </Card>
        </AppLayout>
    );
}
