import { GuideLink } from '@/components/GuideLink';
import { Icon } from '@/components/Icon';
import { cn } from '@/lib/cn';
import type { ServerRole } from '@/types/models';

const roles = {
    unknown: { title: 'Unknown', description: '' },
    app_database: { title: 'App + database', description: 'Everything on one server. The simplest setup.' },
    app: { title: 'App only', description: 'Runs sites with a separate database or none.' },
    database: { title: 'Database only', description: 'PostgreSQL, MySQL or MariaDB for your app servers.' },
} as const;

export const roleTitle = (role: ServerRole) => roles[role].title;

function RoleIcon({ role }: { role: ServerRole }) {
    return (
        <span className="inline-flex items-center gap-0.5">
            {role !== 'database' && <Icon name="site" size={16} />}
            {role !== 'app' && <Icon name="database" size={16} />}
        </span>
    );
}

export function RoleChip({ role }: { role: ServerRole }) {
    return (
        <span className="inline-flex shrink-0 items-center gap-1.5 rounded-md border border-line bg-subtle px-1.5 py-0.5 font-sans text-[11px] font-medium text-fg-2">
            {role !== 'unknown' && <RoleIcon role={role} />}
            {roleTitle(role)}
        </span>
    );
}

export function RoleChoices({
    value,
    onChange,
    error,
    only = ['app_database', 'app', 'database'],
}: {
    value: ServerRole;
    onChange: (role: ServerRole) => void;
    error?: string;
    only?: ServerRole[];
}) {
    return (
        <fieldset>
            <legend className="mb-2 text-[12.5px] font-medium text-fg">Server role</legend>
            <div className={cn('grid gap-2', only.length === 2 ? 'sm:grid-cols-2' : 'sm:grid-cols-3')}>
                {only.map((role) => (
                    <label
                        key={role}
                        className="ui-lift grid cursor-pointer grid-cols-[auto_1fr_auto] items-center gap-x-3 gap-y-0.5 rounded-lg border border-line bg-subtle px-3 py-2.5 text-fg-2 hover:border-line-strong has-checked:border-accent-line has-checked:bg-accent-muted has-checked:text-fg has-focus-visible:outline-2 has-focus-visible:outline-accent-fg sm:grid-cols-[1fr_auto] sm:content-start sm:items-start sm:p-3"
                    >
                        <span className="col-start-1 row-span-2 row-start-1 w-8 sm:row-span-1 sm:mb-1 sm:w-auto">
                            <RoleIcon role={role} />
                        </span>
                        <input
                            type="radio"
                            name="role"
                            className="col-start-3 row-span-2 row-start-1 size-3.5 accent-accent-fg sm:col-start-2 sm:row-span-1"
                            value={role}
                            checked={role === value}
                            onChange={() => onChange(role)}
                        />
                        <span className="col-start-2 row-start-1 text-ui font-medium sm:col-span-2 sm:col-start-1 sm:row-start-2">
                            {roles[role].title}
                        </span>
                        <span className="col-start-2 row-start-2 text-[12px] leading-snug text-fg-muted sm:col-span-2 sm:col-start-1 sm:row-start-3">
                            {roles[role].description}
                        </span>
                    </label>
                ))}
            </div>
            <GuideLink to="server-roles" className="mt-2" />
            {error && <p className="mt-1.5 text-ui text-danger-fg">{error}</p>}
        </fieldset>
    );
}
