// Commands cross one Inertia visit in memory. Keep them out of session storage and history.
export type InstallCommand = { id: string; command: string; wget_command: string; expires_at: string };
let pending: InstallCommand[] = [];
/** One for each new server. */
export function handoff(...commands: InstallCommand[]) {
    pending = commands;
}
export function commandFor(id: string) {
    return pending.find((command) => command.id === id);
}
