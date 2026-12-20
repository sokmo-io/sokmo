// The command crosses one Inertia visit in memory. Keep it out of session storage and history.
export type InstallCommand = { id: string; command: string; wget_command: string; expires_at: string };
let pending: InstallCommand | undefined;
export function handoff(command?: InstallCommand) {
    pending = command;
}
export function commandFor(id: string) {
    return pending?.id === id ? pending : undefined;
}
