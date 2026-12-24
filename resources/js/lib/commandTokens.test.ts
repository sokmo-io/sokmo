import { describe, expect, it } from 'vite-plus/test';

import { commandPieces, commandTokens } from './commandTokens';

const secret = 'Qm7xT2vLr9KpWc4NzHf8Yb3JsDg6RaVe1UtXo5MiEk0SwBqP';
const url = `https://panel.example.com/connect/${secret}`;
const key = `ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI${'k'.repeat(34)} sokmo@bootstrap`;
const authorize = `mkdir -p /root/.ssh && chmod 700 /root/.ssh && (grep -Fqx '${key}' /root/.ssh/authorized_keys || printf '\\n%s\\n' '${key}' >> /root/.ssh/authorized_keys)`;

const commands = [
    `curl -fsSL ${url} | sudo bash`,
    `wget -qO- ${url} | sudo bash`,
    authorize,
    key,
    'ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub',
    'ssh root@203.0.113.8 -p 2222',
    'ssh root@2001:db8::8',
    "ssh root@203.0.113.8 'sudo du -xh --max-depth=3 / /home 2>/dev/null | sort -rh | head -25'",
    "age --decrypt -i sokmo-backup-key.txt -o restore.dump 'it'\\''s here.age'",
    'pg_restore --no-owner -d shop_restored restore.dump',
    `curl -fsSL "https://github.com/sokmo-io/sokmo/releases/latest/download/install.sh" | sudo bash -s -- --version 0.3.0 --domain panel.example.com`,
    'claude mcp add --transport http sokmo https://panel.example.com/mcp --header "Authorization: Bearer YOUR_TOKEN"',
    'codex mcp add sokmo --url https://panel.example.com/mcp && codex mcp login sokmo',
    'ssh -N -L 5433:127.0.0.1:5432 -p 22022 shop@203.0.113.8',
    "an 'open quote & a lone one",
    '',
];

/** Every part that is not plain, as `part:text`. */
const parts = (command: string) =>
    commandTokens(command)
        .filter(({ part }) => part !== 'plain')
        .map(({ part, text }) => `${part}:${text}`);

describe('the parts of a command', () => {
    it.each(commands)('never change what is copied: %s', (command) => {
        const text = commandTokens(command).map((token) => token.text);
        expect(text.join('')).toBe(command);
        const pieces = commandPieces(command).flatMap(({ tokens }) => tokens.map((token) => token.text));
        expect(pieces.join('')).toBe(command);
    });

    it('tells the program, its options, the address, the token and root apart', () => {
        expect(parts(commands[0])).toEqual([
            'program:curl',
            'option:-fsSL',
            'address:https://panel.example.com/connect/',
            `secret:${secret}`,
            'pipe:|',
            'root:sudo',
            'program:bash',
        ]);
    });

    it('starts a new program after each joint, and not after a redirect', () => {
        expect(parts(authorize)).toEqual([
            'program:mkdir',
            'option:-p',
            'pipe:&&',
            'program:chmod',
            'pipe:&&',
            'pipe:(',
            'program:grep',
            'option:-Fqx',
            `text:'${key}'`,
            'pipe:||',
            'program:printf',
            "text:'\\n%s\\n'",
            `text:'${key}'`,
            'pipe:>>',
            'pipe:)',
        ]);
    });

    it('reads the command that runs on another server', () => {
        expect(parts(commands[7])).toEqual([
            'program:ssh',
            'address:root@203.0.113.8',
            "text:'",
            'root:sudo',
            'program:du',
            'option:-xh',
            'option:--max-depth',
            'pipe:2>',
            'pipe:|',
            'program:sort',
            'option:-rh',
            'pipe:|',
            'program:head',
            'option:-25',
            "text:'",
        ]);
    });

    it('keeps an address in quotes readable, and a long file name is no token', () => {
        const [, , , address] = commandTokens(commands[10]).filter(({ text }) => text !== ' ');
        expect(address).toEqual({
            text: 'https://github.com/sokmo-io/sokmo/releases/latest/download/install.sh',
            part: 'address',
        });
        expect(parts('postgres://shop@127.0.0.1:5433/shop')).toEqual(['address:postgres://shop@127.0.0.1:5433/shop']);
        expect(parts('sudo -u postgres psql')).toEqual(['root:sudo', 'option:-u', 'program:psql']);
    });

    it('makes the body of a key quiet', () => {
        expect(parts(key)).toEqual(['program:ssh-ed25519', `secret:${key.split(' ')[1]}`]);
    });
});

it('breaks a line before a pipe and before the token, never in an option', () => {
    const pieces = commandPieces(commands[0])
        .map(({ tokens, whole }) => [tokens.map(({ text }) => text).join(''), whole] as const)
        .filter(([text]) => text !== ' ');
    expect(pieces).toEqual([
        ['curl', true],
        ['-fsSL', true],
        ['https://panel.example.com/connect/', false],
        [secret, false],
        ['| sudo bash', true],
    ]);
});
