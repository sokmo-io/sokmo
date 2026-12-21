import { useState } from 'react';
import { Button } from './Button';
import { Choice, Field, Select, TextInput } from './Field';
import type { ServerOption } from '@/types/models';

export function checkUserName(name: string, taken: string[], reserved: string[]) {
    if (!/^[a-z][a-z0-9_-]{2,31}$/.test(name)) {
        return 'Use 3–32 lowercase letters, digits, dashes or underscores. Start with a letter.';
    }
    if (reserved.includes(name) || name.startsWith('pg_') || name.startsWith('systemd-') || name.startsWith('site_')) {
        return 'That name is reserved.';
    }
    return taken.includes(name) ? 'That name is already in use on this server.' : undefined;
}

export function suggestUser(domain: string, taken: string[], reserved: string[]) {
    let label = domain.split('.')[0];
    try {
        label = new URL('https://' + label + '.example').hostname.split('.')[0];
    } catch {
        label = '';
    }
    const base = /^[a-z][a-z0-9-]{2,}$/.test(label) && !label.startsWith('systemd-') ? label : 'app';
    for (let i = 1; ; i++) {
        const suffix = i === 1 ? '' : String(i);
        const name = base.slice(0, 32 - suffix.length) + suffix;
        if (!checkUserName(name, taken, reserved)) return name;
    }
}

interface Props {
    name: string | null;
    shareWith: string | null;
    sites: NonNullable<ServerOption['site_users']>;
    error?: string;
    change: (name: string | null, shareWith: string | null) => void;
}

export function SiteUser({ name, shareWith, sites, error, change }: Props) {
    const [editing, setEditing] = useState(false);
    const sharing = shareWith !== null;
    if (!editing && !error && !sharing) {
        return (
            <div className="flex items-center gap-2 rounded-md bg-sunken px-3 py-2 text-xs text-fg-muted">
                Runs as <code className="min-w-0 text-fg [overflow-wrap:anywhere]">{name}</code>
                <Button
                    variant="invisible"
                    size="sm"
                    className="ml-auto"
                    aria-label="Change site user"
                    onClick={() => setEditing(true)}
                >
                    Change
                </Button>
            </div>
        );
    }
    return (
        <div className="flex flex-col gap-3">
            {(sites.length > 0 || sharing) && (
                <Choice<'new' | 'share'>
                    name="account"
                    legend="Site user"
                    value={sharing ? 'share' : 'new'}
                    options={[
                        { value: 'new', label: 'Create a new user' },
                        { value: 'share', label: 'Use the same user as another site' },
                    ]}
                    onChange={(value) => {
                        setEditing(true);
                        change(null, value === 'share' ? '' : null);
                    }}
                />
            )}
            {sharing ? (
                <>
                    <Field label="Share with" error={error}>
                        {({ id, invalid, describedBy }) => (
                            <Select
                                id={id}
                                aria-invalid={invalid}
                                aria-describedby={describedBy}
                                value={shareWith}
                                onChange={(event) => change(null, event.target.value)}
                            >
                                <option value="" disabled>
                                    Choose a site
                                </option>
                                {sites.map((site) => (
                                    <option key={site.id} value={site.id}>
                                        {site.name} · {site.domain} · {site.user}
                                    </option>
                                ))}
                            </Select>
                        )}
                    </Field>
                    <p className="text-xs leading-relaxed text-fg-muted">
                        Both sites can read each other's files and .env. SSH access given to this user works for both,
                        and anyone with access can change either site's code. Use this only for sites owned by the same
                        people.
                    </p>
                </>
            ) : (
                <Field label="User name" hint="You can’t change this after creating the site." error={error}>
                    {({ id, invalid, describedBy }) => (
                        <TextInput
                            id={id}
                            mono
                            aria-invalid={invalid}
                            aria-describedby={describedBy}
                            value={name ?? ''}
                            onChange={(event) => {
                                setEditing(true);
                                change(event.target.value, null);
                            }}
                            autoComplete="off"
                            autoCapitalize="none"
                            spellCheck={false}
                        />
                    )}
                </Field>
            )}
        </div>
    );
}
