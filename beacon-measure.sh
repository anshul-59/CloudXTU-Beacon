#!/bin/sh
# beacon-measure.sh [seconds] [program-name]
# Measures CPU and memory of a program (default beacon-responder) and of the whole board
# over a time window (default 180 s). Plain sh, no extra tools: works on BusyBox (Yocto)
# and Debian. It reads /proc with shell built-ins, so the measuring itself costs almost
# nothing (one `sleep` per second).
#   Yocto (root):   sh /tmp/beacon-measure.sh 180
#   Debian:         sudo sh /tmp/beacon-measure.sh 180
DUR=${1:-180}
NAME=${2:-beacon-responder}
CLK=$(getconf CLK_TCK 2>/dev/null); [ -n "$CLK" ] || CLK=100
NCPU=$(grep -c '^processor' /proc/cpuinfo); [ "$NCPU" -ge 1 ] 2>/dev/null || NCPU=1
PAGE_KB=4
TMP=${TMPDIR:-/tmp}/bmeasure.$$
mkdir -p "$TMP" || exit 1
trap 'rm -rf "$TMP"' EXIT

find_pid() {
    for d in /proc/[0-9]*; do
        e=$(readlink "$d/exe" 2>/dev/null) || continue
        [ "${e##*/}" = "$NAME" ] && { echo "${d#/proc/}"; return; }
    done
}
fmt100() { printf '%d.%02d' $(( $1 / 100 )) $(( $1 % 100 )); }

PID=$(find_pid)

snapshot() {   # pid comm jiffies   for every process
    for d in /proc/[0-9]*; do
        read -r line < "$d/stat" 2>/dev/null || continue
        comm=${line#*(}; comm=${comm%%)*}
        rest=${line##*) }
        set -- $rest
        shift 11
        echo "${d#/proc/} $comm $(( $1 + $2 ))"
    done
}

read_cpu() {   # sets C_TOTAL C_IDLE C_FORKS
    read -r _ cu cn cs ci cw cirq csirq cst _ < /proc/stat
    C_TOTAL=$(( cu + cn + cs + ci + cw + cirq + csirq + cst ))
    C_IDLE=$(( ci + cw ))
    C_FORKS=0
    while read -r k v _; do [ "$k" = processes ] && { C_FORKS=$v; break; }; done < /proc/stat
}
read_memavail() {   # sets MEMAV (kB)
    MEMAV=0
    while read -r k v _; do [ "$k" = MemAvailable: ] && { MEMAV=$v; break; }; done < /proc/meminfo
}
read_proc() {   # sets P_J (jiffies) and P_RSS (kB); P_J=-1 if gone
    P_J=-1; P_RSS=0
    [ -n "$PID" ] || return
    read -r line < /proc/$PID/stat 2>/dev/null || return
    rest=${line##*) }; set -- $rest; shift 11
    P_J=$(( $1 + $2 ))
    read -r _ rss _ < /proc/$PID/statm 2>/dev/null && P_RSS=$(( rss * PAGE_KB ))
}

echo "Measuring for ${DUR}s on $(hostname), ${NCPU} CPU(s). Leave the board as it normally runs."
[ -n "$PID" ] && echo "Program: $NAME (pid $PID)" || echo "Program: $NAME is NOT running (system numbers only)"

snapshot > "$TMP/snap0"
read_cpu; PREV_T=$C_TOTAL; PREV_I=$C_IDLE; PREV_F=$C_FORKS; F0=$C_FORKS; T0=$C_TOTAL; I0=$C_IDLE
read_proc; PJ_PREV=$P_J; PJ0=$P_J
read_memavail; MEM0=$MEMAV; MEMMIN=$MEMAV
RSS0=$P_RSS; RSSMAX=$P_RSS; RSSMIN=$P_RSS
SYSMAX=0; SYSHI=0; PMAX=0; FORKMAX=0; PHI=0
tick=0
while [ $tick -lt $DUR ]; do
    sleep 1
    tick=$(( tick + 1 ))
    read_cpu
    dt=$(( C_TOTAL - PREV_T )); di=$(( C_IDLE - PREV_I )); df=$(( C_FORKS - PREV_F ))
    if [ $dt -gt 0 ]; then
        busy=$(( (dt - di) * 1000 / dt ))                    # per mille
        [ $busy -gt $SYSMAX ] && SYSMAX=$busy
        [ $busy -gt 500 ] && SYSHI=$(( SYSHI + 1 ))
    fi
    [ $df -gt $FORKMAX ] && FORKMAX=$df
    PREV_T=$C_TOTAL; PREV_I=$C_IDLE; PREV_F=$C_FORKS
    if [ -n "$PID" ]; then
        read_proc
        if [ $P_J -ge 0 ]; then
            dj=$(( P_J - PJ_PREV )); PJ_PREV=$P_J
            pp=$(( dj * 100 / CLK ))                          # % of one core in this second
            [ $pp -gt $PMAX ] && PMAX=$pp
            [ $pp -gt 10 ] && PHI=$(( PHI + 1 ))
            [ $P_RSS -gt $RSSMAX ] && RSSMAX=$P_RSS
            [ $P_RSS -lt $RSSMIN ] && RSSMIN=$P_RSS
            RSSEND=$P_RSS; PJ_END=$P_J
        fi
    fi
    if [ $(( tick % 5 )) -eq 0 ]; then
        read_memavail; [ $MEMAV -lt $MEMMIN ] && MEMMIN=$MEMAV
    fi
done
read_cpu; T1=$C_TOTAL; I1=$C_IDLE; F1=$C_FORKS
read_memavail; MEM1=$MEMAV
snapshot > "$TMP/snap1"
HWM=""; [ -n "$PID" ] && HWM=$(grep VmHWM /proc/$PID/status 2>/dev/null | tr -s ' ' | cut -d' ' -f2)

DT=$(( T1 - T0 )); DI=$(( I1 - I0 ))
SYSAVG=$(( (DT - DI) * 10000 / DT ))        # % x100 of the whole machine
FORKS=$(( F1 - F0 ))

echo ""
echo "================ RESULT (${DUR}s) ================"
if [ -n "$PID" ] && [ -n "${PJ_END:-}" ]; then
    TOTJ=$(( PJ_END - PJ0 ))
    echo "$NAME"
    echo "  CPU average : $(fmt100 $(( TOTJ * 10000 / (CLK * DUR) )))% of one core   (busiest second: ${PMAX}%, seconds above 10%: $PHI)"
    echo "  Memory (RSS): start $RSS0 kB, min $RSSMIN kB, max $RSSMAX kB, end ${RSSEND:-?} kB, peak since start ${HWM:-?} kB"
elif [ -n "$PID" ]; then
    echo "$NAME stopped during the test"
fi
echo "Whole board"
echo "  CPU average : $(fmt100 $SYSAVG)% of all ${NCPU} CPU(s)   (busiest second: $(( SYSMAX / 10 )).$(( SYSMAX % 10 ))%, seconds above 50%: $SYSHI)"
echo "  New processes: $FORKS in ${DUR}s ($(fmt100 $(( FORKS * 100 / DUR ))) per second), most in one second: $FORKMAX"
echo "  MemAvailable : start $MEM0 kB, lowest $MEMMIN kB, end $MEM1 kB   (lowest drop: $(( MEM0 - MEMMIN )) kB)"
echo ""
echo "Top CPU users during the window (share of one core)"
awk -v clk="$CLK" -v dur="$DUR" '
    NR==FNR { j0[$1]=$3; next }
    ($1 in j0) { d=$3-j0[$1]; if (d>0) printf "%8.2f%%  %s (pid %s)\n", d*100/(clk*dur), $2, $1 }
' "$TMP/snap0" "$TMP/snap1" | sort -rn | head -8
echo ""
echo "Note: programs that started and ended inside the window do not appear in the list above;"
echo "the New processes line counts them."
