import { CopyButton } from './Actions';

/** A command as a small terminal: a header with what it is and a Copy button, the command below. */
export function CommandBox({ value, label, primary = false }: { value: string; label: string; primary?: boolean }) {
    return (
        <div className="overflow-hidden rounded-md border border-line bg-code">
            <div className="flex items-center justify-between gap-2 border-b border-line px-3 py-1.5">
                <span className="font-mono text-[11px] text-fg-subtle">
                    {/^ssh-(ed25519|rsa) /.test(value) ? 'key' : 'bash'}
                </span>
                <CopyButton
                    value={value}
                    label={label}
                    size="sm"
                    variant={primary ? 'primary' : 'default'}
                    className="tap-compact pointer-coarse:h-8!"
                />
            </div>
            <code className="block select-all px-3 py-2.5 font-mono text-[11.5px] leading-relaxed break-all text-code-fg">
                {value}
            </code>
        </div>
    );
}
