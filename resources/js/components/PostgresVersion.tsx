import { Field } from '@/components/Field';
import { Picker, type PickOption } from '@/components/Picker';

export interface PostgresChoice {
    version: number;
    /** The month of its last fixes, such as "November 2030". */
    until: string;
}

/** The suggested one first, then the newest first. Short months, so that a phone shows the year. */
function items(versions: PostgresChoice[], suggested: number): PickOption[] {
    const first = versions.filter((one) => one.version === suggested);
    const rest = versions.filter((one) => one.version !== suggested);
    return [...first, ...rest].map(({ version, until }) => ({
        value: String(version),
        label: String(version),
        badge: version === suggested ? 'suggested' : version > suggested ? 'new' : undefined,
        hint: `Fixes until ${until.replace(/^(\w{3})\w*/, '$1')}`,
    }));
}

/** Which PostgreSQL a new server gets, closed until someone wants another one. */
export function PostgresVersion({
    versions,
    suggested,
    value,
    onChange,
    error,
}: {
    versions: PostgresChoice[];
    suggested: number;
    value: number;
    onChange: (version: number) => void;
    error?: string;
}) {
    return (
        <details open={error ? true : undefined}>
            <summary className="cursor-pointer py-1 text-ui text-fg-2">Advanced</summary>
            <Field
                className="mt-3"
                label="PostgreSQL version"
                hint={`Sokmo suggests ${suggested}: the newest that has had a year of fixes. Choose an older one only for an app that needs it. A server keeps its version.`}
                error={error}
            >
                {({ id, invalid, describedBy }) => (
                    <Picker
                        label="PostgreSQL version"
                        id={id}
                        describedBy={describedBy}
                        invalid={invalid}
                        value={String(value)}
                        options={items(versions, suggested)}
                        onChange={(version) => onChange(Number(version))}
                    />
                )}
            </Field>
        </details>
    );
}
