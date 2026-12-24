import { Button } from './Button';
import { Field, TextInput } from './Field';
import type { SharedUser } from '@/types/models';
import { Picker } from '@/components/Picker';
import { plural } from '@/lib/format';

export function checkUserName(name: string, taken: string[], reserved: string[]) {
    if (!/^[a-z][a-z0-9_-]{2,31}$/.test(name)) {
        return 'Use 3–32 lowercase letters, digits, dashes or underscores. Start with a letter.';
    }
    if (reserved.includes(name) || name.startsWith('pg_') || name.startsWith('systemd-') || name.startsWith('site_')) {
        return 'That name is reserved.';
    }
    return taken.includes(name) ? 'That name is already in use on this server.' : undefined;
}

/** The name of the site, as far as a Linux user can have it. */
export function suggestUser(site: string, taken: string[], reserved: string[], separator = '') {
    const base = /^[a-z][a-z0-9-]{2,}$/.test(site) && !site.startsWith('systemd-') ? site : 'app';
    // Every name that begins with `site_` belongs to Sokmo.
    const between = base === 'site' ? '' : separator;
    for (let i = 1; ; i++) {
        const suffix = i === 1 ? '' : between + i;
        const name = base.slice(0, 32 - suffix.length) + suffix;
        if (!checkUserName(name, taken, reserved)) return name;
    }
}

interface Props {
    /** The suggestion, until a person types a name. */
    name: string | null;
    shareWith: string | null;
    /** Those that are there already. */
    users: SharedUser[];
    /** Why the server cannot lend one. */
    refusal?: string;
    /** A server is chosen. */
    hasServer: boolean;
    error?: string;
    /** A name of null goes back to the suggestion. */
    change: (name: string | null, shareWith: string | null) => void;
}

interface NameProps {
    /** The suggestion, until a person types a name. */
    name: string;
    error?: string;
    /** Null goes back to the suggestion. */
    change: (name: string | null) => void;
}

function NameInput({ id, field, invalid, describedBy, name, change }: Omit<NameProps, 'error'> & InputProps) {
    return (
        <TextInput
            id={id}
            name={field}
            mono
            aria-invalid={invalid}
            aria-describedby={describedBy}
            value={name}
            onChange={(event) => change(event.target.value)}
            onBlur={() => {
                const typed = name.trim();
                if (typed !== name || !typed) change(typed || null);
            }}
            maxLength={32}
            autoComplete="off"
            autoCapitalize="none"
            spellCheck={false}
        />
    );
}

interface InputProps {
    id: string;
    field: string;
    invalid: boolean;
    describedBy?: string;
}

/** The login of the site in its database, which has the same name. */
export function DatabaseUser({ name, error, change }: NameProps) {
    return (
        <Field
            label="Database user"
            hint="Sokmo makes the database and its user with this name. You can’t rename them later."
            error={error}
        >
            {(input) => <NameInput {...input} field="database_user" name={name} change={change} />}
        </Field>
    );
}

/** Each Linux user with the sites that run as it. The search finds it by every one of them. */
const choices = (users: SharedUser[]) =>
    users.map(({ id, user, sites }) => ({
        value: id,
        label: user,
        hint: sites.length > 1 ? `${sites[0].domain} and ${plural(sites.length - 1, 'more site')}` : sites[0]?.domain,
        words: sites.map((site) => `${site.name} ${site.domain}`).join(' '),
    }));

/** Who the site runs as: a Linux user of its own, or one that is there already. */
export function SiteUser({ name, shareWith, users, refusal, hasServer, error, change }: Props) {
    const existing = shareWith !== null;
    const action = (
        <Button
            variant="invisible"
            size="sm"
            className="-my-2 -mr-2 shrink-0"
            onClick={() => change(null, existing ? null : users.length === 1 ? users[0].id : '')}
        >
            {existing ? 'Make a new user' : 'Use an existing user'}
        </Button>
    );
    if (!existing) {
        return (
            <Field
                label="Linux user"
                action={action}
                hint="Sokmo makes this user for the site. You can’t rename it later."
                error={error}
            >
                {(input) => (
                    <NameInput {...input} field="user_name" name={name ?? ''} change={(next) => change(next, null)} />
                )}
            </Field>
        );
    }
    return (
        <Field
            label="Linux user"
            action={action}
            hint={
                users.length > 0
                    ? 'All sites of one user can read each other’s files and .env, and SSH access works for all of them. Use this only for sites owned by the same people.'
                    : hasServer
                      ? (refusal ??
                        'No user on this server can be used yet. The user of a site is here once the setup of that site has ended well.')
                      : 'Pick a server to see its users.'
            }
            error={users.length > 0 ? error : undefined}
        >
            {({ id, invalid, describedBy }) => (
                <Picker
                    label="Linux user"
                    id={id}
                    describedBy={describedBy}
                    invalid={invalid}
                    value={shareWith}
                    disabled={users.length === 0}
                    placeholder={users.length > 0 ? 'Choose a user' : hasServer ? 'None yet' : 'Pick a server first'}
                    searchPlaceholder="Find a user or a site"
                    options={choices(users)}
                    note="Only users that Sokmo made for a site on this server."
                    onChange={(site) => change(null, site)}
                />
            )}
        </Field>
    );
}
