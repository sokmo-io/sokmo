#!/usr/bin/env python3
"""Runs a command on a pseudo terminal, types answers, and prints what a person sees at the end.

  on-a-terminal.py [--size 24x80] [--raw FILE] [<text to wait for> <what to type>]… -- <command>…
  on-a-terminal.py --none -- <command>…      without any terminal, as in cron or `ssh host command`

Standard input of the command is closed, as after `curl … | bash`. \\r in an answer is Enter and \\x03 is
Ctrl+C. The exit code is the one of the command, or 99 when a text or the end did not come within 60 seconds.
"""
import fcntl
import os
import pty
import re
import select
import struct
import subprocess
import sys
import termios
import time


CODE = r"\x1b\[[0-9;?]*[A-Za-z]"


def show(raw, rows, columns):
    """The lines of a terminal after `raw`, with the signs that this installer uses."""
    lines, row, column, top = [[]], 0, 0, 0
    for part in re.findall(CODE + "|.", raw, re.S):
        if part[0] == "\x1b":
            number = int(re.sub(r"\D", "", part) or 1)
            if part[-1] == "A":
                row = max(top, row - number)
            elif part[-1] == "B":
                row = min(len(lines) - 1, row + number)
            elif part[-1] == "K":
                del lines[row][column:]
        elif part == "\r":
            column = 0
        else:
            if part == "\n" or column == columns:
                row += 1
                column = column if part == "\n" else 0
                if row == len(lines):
                    lines.append([])
                top = max(top, row - rows + 1)
            if part >= " ":
                line = lines[row]
                line += " " * (column + 1 - len(line))
                line[column] = part
                column += 1
    return "\n".join("".join(line).rstrip() for line in lines)


def main():
    options, command = sys.argv[1:], []
    if "--" in options:
        at = options.index("--")
        options, command = options[:at], options[at + 1 :]
    if options == ["--none"]:
        return subprocess.run(command, stdin=subprocess.DEVNULL, start_new_session=True).returncode
    size, raw_file = "24x80", None
    while options and options[0].startswith("--"):
        name, value, *options = options
        if name == "--size":
            size = value
        else:
            raw_file = value
    rows, columns = map(int, size.split("x"))

    child, terminal = pty.fork()
    if child == 0:
        fcntl.ioctl(1, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, 0, 0))
        os.dup2(os.open(os.devnull, os.O_RDONLY), 0)
        os.execvp(command[0], command)
    seen, looked, limit, late = b"", 0, time.time() + 60, False
    while True:
        if options:
            text = re.sub(CODE, "", seen.decode(errors="ignore"))
            at = text.find(options[0], looked)
            if at >= 0:
                # The question may still be on its way to `read`.
                time.sleep(0.1)
                looked = at + len(options[0])
                os.write(terminal, options[1].encode().decode("unicode_escape").encode())
                options, limit = options[2:], time.time() + 60
                continue
        if time.time() > limit:
            os.kill(child, 9)
            late = True
            break
        if select.select([terminal], [], [], 0.2)[0]:
            try:
                data = os.read(terminal, 65536)
            except OSError:
                data = b""
            if not data:
                break
            seen += data
    status = os.waitstatus_to_exitcode(os.waitpid(child, 0)[1])
    if raw_file:
        with open(raw_file, "wb") as file:
            file.write(seen)
    print(show(seen.decode(errors="replace"), rows, columns))
    if late or options:
        print(f"This did not come: {options[0] if options else 'the end'}", file=sys.stderr)
        return 99
    return status if status >= 0 else 128 - status


if __name__ == "__main__":
    sys.exit(main())
