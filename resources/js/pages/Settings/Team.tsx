import { usePage } from '@inertiajs/react';
import { Card, CardHeader } from '@/components/Card';
import { PageHeader } from '@/components/PageHeader';
import { SettingsNav, StatusChip } from '@/components/SettingsNav';
import type { TeamRole } from '@/types/shared';

export default function Team({ members }: { members: { name: string; role: TeamRole }[] }) {
    const { team } = usePage().props;
    return (
        <>
            <PageHeader title="Team" crumbs={[{ label: 'Settings' }, { label: 'Team' }]} />
            <SettingsNav />
            <Card>
                <CardHeader title={team?.name ?? 'Team'} description="Members and roles" />
                <ul className="divide-y divide-line-muted border-t border-line">
                    {members.map((member, i) => (
                        <li key={i} className="flex items-center justify-between gap-4 px-4 py-3 text-ui">
                            <span>{member.name}</span>
                            <StatusChip tone="muted">{member.role}</StatusChip>
                        </li>
                    ))}
                </ul>
            </Card>
        </>
    );
}
