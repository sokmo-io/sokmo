import { Choice } from '@/components/Field';
import { roles } from '@/lib/roles';
import type { TeamRole } from '@/types/shared';

export function RolePicker({
    value,
    options,
    onChange,
    error,
}: {
    value: TeamRole;
    options: TeamRole[];
    onChange: (role: TeamRole) => void;
    error?: string;
}) {
    return (
        <Choice
            legend="Role"
            name="role"
            value={value}
            options={options.map((role) => ({
                value: role,
                label: <span className="capitalize">{role}</span>,
                description: roles[role],
            }))}
            onChange={onChange}
            error={error}
        />
    );
}
