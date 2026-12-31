import { Choice } from '@/components/Field';
import { roles } from '@/lib/roles';
import type { SavedRole, TeamRole } from '@/types/shared';

export function RolePicker({
    value,
    options,
    onChange,
    error,
}: {
    value: SavedRole;
    options: TeamRole[];
    onChange: (role: TeamRole) => void;
    error?: string;
}) {
    return (
        <Choice
            legend="Role"
            name="role"
            value={value === 'unknown' ? null : value}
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
