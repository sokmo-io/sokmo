import { Choice, Field, TextInput } from '@/components/Field';
import { runtimeName } from '@/components/icons/Chips';
import { PhpField } from '@/components/RepositoryFindings';
import { phpReason } from '@/lib/findings';
import { kindName } from '@/lib/kinds';
import type { Runtime } from '@/types/models';
import type { NewSite } from './useNewSite';

export function RuntimeField({ site }: { site: NewSite }) {
    return (
        <Choice<Runtime>
            legend="Runtime"
            name="runtime"
            value={site.runtime}
            onChange={site.chooseRuntime}
            error={site.errors.runtime}
            options={(['rust', 'go', 'php'] as const).map((value) => ({
                value,
                label: runtimeName(value),
                description: kindName[value],
            }))}
        />
    );
}

export function PhpVersion({ site }: { site: NewSite }) {
    const { php, php_version, errors, set } = site;
    if (!php) return null;
    return (
        <PhpField
            php={php}
            value={php_version}
            error={errors.php_version && (php.suggested ? errors.php_version : phpReason(php))}
            onChange={(version) => set('php_version', version)}
        />
    );
}

/** With `focus` somebody asked to change it a moment ago. */
export function BinaryField({ site, focus }: { site: NewSite; focus?: boolean }) {
    return (
        <Field label="Binary name" hint="The file your CI build produces." error={site.errors.binary_name}>
            {({ id, describedBy, invalid }) => (
                <TextInput
                    id={id}
                    mono
                    autoFocus={focus}
                    aria-describedby={describedBy}
                    aria-invalid={invalid}
                    value={site.binary_name}
                    onChange={(event) => site.nameBinary(event.target.value.trim())}
                    autoComplete="off"
                    autoCapitalize="none"
                    spellCheck={false}
                    required
                />
            )}
        </Field>
    );
}
