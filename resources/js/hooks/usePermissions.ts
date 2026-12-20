import { usePage } from '@inertiajs/react';

export function usePermissions() {
    const { team, teams } = usePage().props;
    const role = teams?.find((entry) => entry.id === team?.id)?.role;
    const manage = role === 'owner' || role === 'admin';
    return { role, manage, deploy: manage || role === 'deployer' };
}
