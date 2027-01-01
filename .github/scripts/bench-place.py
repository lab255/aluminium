#!/usr/bin/env python3
"""Whether benchmarks that were slower on every attempt are so wherever the
linker puts the code.

    bench-place.py <benchmark id>...

The same instructions may run at half the speed some bytes further on: on one
runner's processor `rows/select_all` takes 187 or 310 us, each binary always
the same, so that measuring it again settles nothing (docs/TESTING.md,
"Benchmarks"). Here base and head are each linked four times, the code moved by
0, 16, 32 and 48 bytes. What counts is the fastest of each side's four: the
benchmark is red if head's is slower than base's by more than the threshold.

Exits 0 only when that was measured for each benchmark and none is slower. In
any other case the result stays red as measured (exit 1), and the reason is
printed: more than five benchmarks (no placement slows so many at once), a link
that fails, code that did not move, a benchmark that gave no time, or no time
left. Both are written to the job's summary too.

    BENCH      the benchmark command, as for bench-check.sh
    BASE_DIR   the checkout of the base, which builds in its own target/.
               Without it base is head without its seeded slowdown, as in the
               check's self-test
    MEASURED   a file with the table that was red
"""

import json
import os
import pathlib
import re
import shlex
import subprocess
import sys
import tempfile
import time

MOST = 5
BYTES = (0, 16, 32, 48)
# In seconds: all of it, so that the job keeps its time limit.
BUDGET = float(os.environ.get("PLACE_BUDGET", 15 * 60))
THRESHOLD = float(os.environ.get("ALUMINIUM_BENCH_THRESHOLD", 0.5))
LINKER = pathlib.Path(__file__).resolve().with_name("bench-place-cc.sh")
END = time.monotonic() + BUDGET


class NoAnswer(Exception):
    """The placements do not say anything."""


def run(command, **options):
    left = END - time.monotonic()
    if left <= 0:
        raise NoAnswer(f"no time left of {BUDGET:.0f} s")
    try:
        done = subprocess.run(
            command, stdout=subprocess.PIPE, text=True, timeout=left, **options
        )
    except subprocess.TimeoutExpired:
        raise NoAnswer(f"no time left of {BUDGET:.0f} s") from None
    except OSError as error:
        raise NoAnswer(f"{command[0]}: {error}") from None
    if done.returncode:
        raise NoAnswer(f"exit {done.returncode} from: {shlex.join(map(str, command))}")
    return done.stdout


class Side:
    """Base or head: its checkout, and its programs in four placements."""

    def __init__(self, name, work, root):
        self.name = name
        self.work = work
        self.root = root or pathlib.Path.cwd()
        self.env = dict(os.environ)
        if root:
            self.env["CARGO_TARGET_DIR"] = str(root / "target")
        if name == "base":
            for seed in ("ALUMINIUM_BENCH_SLOWDOWN", "ALUMINIUM_BENCH_SLOW_PLACE"):
                self.env.pop(seed, None)
        command = shlex.split(os.environ["BENCH"])
        if "--" in command:
            command = command[: command.index("--")]
        self.cargo, self.options, self.programs = command[0], [], []
        rest = iter(command[2:])
        for option in rest:
            if option == "--bench":
                self.programs.append(next(rest))
            else:
                self.options.append(option)

    def owners(self):
        """Which program has each benchmark, and where its package is."""
        names = [word for program in self.programs for word in ("--bench", program)]
        told = run(
            [self.cargo, "bench", *self.options, *names]
            + ["--no-run", "--message-format=json-render-diagnostics"],
            cwd=self.root,
            env=self.env,
        )
        owners = {}
        for line in told.splitlines():
            message = json.loads(line) if line.startswith("{") else {}
            program = message.get("executable")
            name = message.get("target", {}).get("name")
            if not program or name not in self.programs:
                continue
            package = pathlib.Path(message["manifest_path"]).parent
            listed = run([program, "--bench", "--list"], cwd=package, env=self.env)
            for benchmark in re.findall(r"^(.+): benchmark$", listed, re.M):
                owners[benchmark] = (name, package)
        return owners

    def link(self, program):
        out = self.work / self.name / program
        out.mkdir(parents=True)
        # A path of its own: to cargo it is another command, and so it links.
        linker = out / "cc"
        linker.symlink_to(LINKER)
        run(
            [self.cargo, "rustc", *self.options, "--bench", program]
            + ["--profile", "bench", "--", "-C", f"linker={linker}"],
            cwd=self.root,
            env={**self.env, "PLACE_OUT": str(out)},
        )
        places = {bytes: functions(out / f"{bytes}.map") for bytes in BYTES}
        for bytes in BYTES[1:]:
            both = places[0].keys() & places[bytes].keys()
            moved = sum(places[bytes][f] - places[0][f] == bytes for f in both)
            if not both or moved < 0.95 * len(both):
                raise NoAnswer(
                    f"the code of {self.name}'s {program} did not move by {bytes} "
                    f"bytes ({moved} of {len(both)} functions did)"
                )
        return out

    def time(self, benchmark, program, package, bytes):
        """The median in nanoseconds."""
        home = self.work / self.name / f"{program}-{bytes}"
        run(
            [self.work / self.name / program / str(bytes), "--bench", "--noplot"]
            + ["--warm-up-time", "1", "--measurement-time", "2"]
            + ["--save-baseline", "placed", f"^{re.escape(benchmark)}$"],
            cwd=package,
            env={**self.env, "CRITERION_HOME": str(home)},
        )
        for file in home.glob("**/placed/benchmark.json"):
            if identity(json.loads(file.read_text())) == benchmark:
                estimates = json.loads(file.with_name("estimates.json").read_text())
                return estimates["median"]["point_estimate"]
        raise NoAnswer(f"{self.name}'s {benchmark} gave no time")


def identity(told):
    parts = (told.get(key) for key in ("group_id", "function_id", "value_str"))
    return "/".join(part for part in parts if part)


def functions(path):
    """The address of each of Aluminium's functions in lld's map: an output
    section's line has its name at once, one of a symbol 16 columns later."""
    try:
        lines = path.read_text(errors="replace").splitlines()
    except OSError:
        raise NoAnswer(f"no map from the linker at {path}") from None
    found, in_text = {}, False
    for line in lines:
        row = re.match(r" *([0-9a-f]+) +[0-9a-f]+ +[0-9a-f]+ +\d+ ( *)(.*)", line)
        if not row:
            continue
        address, indent, name = int(row[1], 16), len(row[2]), row[3]
        if indent == 0:
            in_text = name == ".text"
        elif in_text and indent == 16 and "aluminium" in name:
            found.setdefault(name, address)
    return found


def place(benchmarks, work):
    """The times of each benchmark: {benchmark: {side: [four medians]}}."""
    base = os.environ.get("BASE_DIR")
    sides = [
        Side("base", work, pathlib.Path(base).resolve() if base else None),
        Side("head", work, None),
    ]
    at = {}
    for side in sides:
        owners = side.owners()
        for benchmark in benchmarks:
            if benchmark not in owners:
                raise NoAnswer(f"no program of {side.name}'s has {benchmark}")
            at[side.name, benchmark] = owners[benchmark]
        for program in sorted({at[side.name, b][0] for b in benchmarks}):
            print(f"bench-place: linking {side.name}'s {program}", flush=True)
            side.link(program)
    times = {b: {side.name: [] for side in sides} for b in benchmarks}
    for benchmark in benchmarks:
        for bytes in BYTES:
            # One after the other, so that both have the same neighbours.
            for side in sides:
                took = side.time(benchmark, *at[side.name, benchmark], bytes)
                times[benchmark][side.name].append(took)
    return times


def table(times):
    """The lines, and the benchmarks that are slower."""
    moved = " ".join(f"{'+' + str(b):>9}" for b in BYTES)
    lines = [f"{'median in us, code moved by (bytes)':45} side {moved}   fastest"]
    slower = []
    for benchmark, sides in times.items():
        for side, took in sides.items():
            row = " ".join(f"{t / 1000:9.2f}" for t in took)
            lines.append(f"{benchmark:45} {side} {row} {min(took) / 1000:9.2f}")
        change = min(sides["head"]) / min(sides["base"]) - 1
        verdict = "SLOWER" if change > THRESHOLD else "ok"
        lines.append(f"{benchmark:45} {change:+.1%}  {verdict}")
        if verdict == "SLOWER":
            slower.append(benchmark)
    return lines, slower


def main():
    benchmarks = sys.argv[1:]
    report, green = [], False
    try:
        if not benchmarks:
            raise NoAnswer("no benchmark was named")
        if len(benchmarks) > MOST:
            raise NoAnswer(
                f"{len(benchmarks)} benchmarks are slower, more than {MOST}: "
                "no placement of the code does that"
            )
        with tempfile.TemporaryDirectory(prefix="bench-place.") as work:
            times = place(benchmarks, pathlib.Path(work))
        report, slower = table(times)
        green = not slower
        if green:
            said = (
                "green by the placement of the code: slower as measured, and not "
                f"in the fastest of four placements: {', '.join(benchmarks)}"
            )
        else:
            said = f"red in the fastest of four placements too: {', '.join(slower)}"
    except NoAnswer as reason:
        said = f"red as measured, the placements say nothing: {reason}"
    measured = os.environ.get("MEASURED")
    first = pathlib.Path(measured).read_text().splitlines() if measured else []
    print(f"::{'warning' if green else 'error'}::bench-place: {said}")
    print("\n".join(["as measured:", *first, "", "in four placements:", *report]))
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as summary:
            print(f"### Benchmarks: {said}\n", file=summary)
            for title, lines in (("As measured", first), ("In four placements", report)):
                if lines:
                    print(f"{title}:\n\n```", *lines, "```\n", sep="\n", file=summary)
    return 0 if green else 1


if __name__ == "__main__":
    sys.exit(main())
