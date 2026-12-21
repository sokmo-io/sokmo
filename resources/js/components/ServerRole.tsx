import { Icon } from '@/components/Icon';
import type { ServerRole } from '@/types/models';

const roles = {
    app_database: { title: 'App + database', description: 'Everything on one server. The simplest setup.' },
    app: { title: 'App only', description: 'Runs sites using a database server.' },
    database: { title: 'Database only', description: 'PostgreSQL for your app servers.' },
} as const;

function RoleIcon({ role }: { role: ServerRole }) {
    return (
        <span className="inline-flex items-center gap-0.5">
            {role !== 'database' && <Icon name="site" size={15} />}
            {role !== 'app' && <Icon name="database" size={15} />}
        </span>
    );
}

export function RoleChip({ role }: { role: ServerRole }) {
    return (
        <span className="inline-flex shrink-0 items-center gap-1.5 rounded-md border border-line bg-subtle px-1.5 py-0.5 font-sans text-[11px] font-medium text-fg-2">
            <RoleIcon role={role} />
            {roles[role].title}
        </span>
    );
}

export function RoleChoices({
    value,
    onChange,
    error,
}: {
    value: ServerRole;
    onChange: (role: ServerRole) => void;
    error?: string;
}) {
    return (
        <fieldset>
            <legend className="mb-2 text-[12.5px] font-medium text-fg">Server role</legend>
            <div className="grid gap-2 sm:grid-cols-3">
                {(Object.keys(roles) as ServerRole[]).map((role) => (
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
            {value === 'app' && (
                <p className="mt-2 text-ui text-fg-muted">
                    Adding sites here will be available when you can connect a database server.
                </p>
            )}
            {error && <p className="mt-1.5 text-ui text-danger-fg">{error}</p>}
        </fieldset>
    );
}
