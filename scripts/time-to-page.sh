#!/bin/sh
# Times how long the release build takes from starting to showing the first
# page of a document, and prints the median of several launches, in
# milliseconds. Build first with `cargo build --release`.
#
#   sh scripts/time-to-page.sh FILE.pdf [LAUNCHES]
#
# Each launch is timed twice: by the app, from the start of `main` to the
# frame that first shows a page, and by this script, from starting the
# process to the moment the app says so, which also counts loading the
# program and its libraries. With MOONOWL_TIME_TO_PAGE set, the app says
# so as soon as that frame is on the screen, and quits before it saves
# anything. Every launch uses one settings folder of its own, so the
# installed app's settings do not change the result. The first launch is
# not counted, since it writes the shipped themes into that folder and
# fills the system's file caches.
set -eu

[ $# -ge 1 ] || { echo "Usage: sh scripts/time-to-page.sh FILE.pdf [LAUNCHES]" >&2; exit 2; }
[ -f "$1" ] || { echo "No such file: $1" >&2; exit 2; }
# The file's whole path, taken before the script moves to the repository.
# An empty CDPATH, since with one set, cd prints the folder it went to.
file=$(CDPATH= cd "$(dirname "$1")" && pwd)/$(basename "$1")
CDPATH= cd "$(dirname "$0")/.."
launches=${2:-10}
case $launches in ''|*[!0-9]*) launches=0 ;; esac
[ "$launches" -ge 1 ] || { echo "LAUNCHES is a whole number of 1 or more." >&2; exit 2; }
app=target/release/Moonowl
[ -x "$app" ] || { echo "Build the app first: cargo build --release" >&2; exit 1; }

# A short path, since the single-instance socket fails past about 104
# characters.
config=$(mktemp -d /tmp/moonowl-timing.XXXXXX)
trap 'rm -rf "$config"' EXIT

inside=""
outside=""
run=0
while [ "$run" -le "$launches" ]; do
	# A launch that never shows a page is stopped after 30 seconds.
	result=$(MOONOWL_CONFIG="$config" MOONOWL_TIME_TO_PAGE=1 MOONOWL_PDFIUM=pdfium/lib \
		perl -MTime::HiRes=time -e '
			my $start = time;
			my $pid = open(my $app, "-|") // die;
			if ($pid == 0) { open STDERR, ">", "/dev/null"; exec @ARGV or exit 127 }
			local $SIG{ALRM} = sub { kill "KILL", $pid; die "The app showed no page within 30 seconds.\n" };
			alarm 30;
			while (<$app>) {
				printf "%d %d\n", $1, (time - $start) * 1000 if /^first page shown after (\d+) ms$/;
			}
			close $app;
		' "$app" "$file")
	if [ "$run" -gt 0 ]; then
		set -- $result
		[ $# -eq 2 ] || { echo "Launch $run did not report a time." >&2; exit 1; }
		inside="$inside $1"
		outside="$outside $2"
	fi
	run=$((run + 1))
done

median() {
	printf '%s\n' $1 | sort -n | awk '{ value[NR] = $1 } END {
		if (NR % 2) print value[(NR + 1) / 2]; else print int((value[NR / 2] + value[NR / 2 + 1]) / 2)
	}'
}
echo "Median of $launches launches of $(basename "$file"):"
echo "  from main to the first page shown: $(median "$inside") ms"
echo "  from starting the process to the first page shown: $(median "$outside") ms"
