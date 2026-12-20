import { usePage } from '@inertiajs/react';
import { Card } from '@/components/Card';
import { PageHeader } from '@/components/PageHeader';
import { SettingsNav } from '@/components/SettingsNav';

export default function Profile() {
    const { auth } = usePage().props;
    return (
        <>
            <PageHeader title="Profile" crumbs={[{ label: 'Settings' }, { label: 'Profile' }]} />
            <SettingsNav />
            <Card className="p-4">
                <h2 className="text-title">{auth.user?.name}</h2>
                <p className="mt-1 text-ui text-fg-muted [overflow-wrap:anywhere]">{auth.user?.email}</p>
            </Card>
        </>
    );
}
