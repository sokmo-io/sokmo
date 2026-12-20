import { FormLayout, Context } from '@/layouts/FormLayout';
import { Link, usePage } from '@inertiajs/react';
import { Card, CardHeader } from '@/components/Card';
import { PageHeader } from '@/components/PageHeader';
import { SettingsNav } from '@/components/SettingsNav';

export default function Profile() {
    const { auth, team } = usePage().props;
    return (
        <>
            <PageHeader title="Profile" crumbs={[{ label: 'Settings' }, { label: 'Profile' }]} />
            <SettingsNav />
            <FormLayout
                aside={
                    <Context icon="team" title="Current workspace">
                        <p>{team?.name}</p>
                        <Link href="/settings/team" className="text-accent-fg hover:underline">
                            Members and roles
                        </Link>
                    </Context>
                }
            >
                <Card>
                    <CardHeader
                        title="Signed in as"
                        icon="user"
                        actions={
                            <Link className="text-accent-fg hover:underline" href="/settings/security">
                                Security
                            </Link>
                        }
                    />
                    <div className="px-4 pb-4">
                        <p className="text-title [overflow-wrap:anywhere]">{auth.user?.name}</p>
                        <p className="mt-1 text-ui text-fg-muted [overflow-wrap:anywhere]">{auth.user?.email}</p>
                    </div>
                </Card>
            </FormLayout>
        </>
    );
}
