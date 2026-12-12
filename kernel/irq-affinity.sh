#!/bin/sh
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
#
# Spread the busy device interrupts over the housekeeping cores (run at boot by
# irq-affinity.service, after trillium-cpu-isolation.service; safe to rerun):
#   USB bus 1 (xhci-hcd:usb1: USB microphones and controllers)  -> CPU 2
#   network (eth*)                                               -> CPU 1
#   NVMe queues (nvme0q0, nvme0q1, ...)                          -> CPU 0
#   PCIe root complex (PCIe PME, aerdrv, bwctrl; brcm-pcie)      -> CPU 0-2
#   everything else                                              -> CPU 0-2 as before
# The audio core (CPU 3) is never put in any mask; an IRQ found with it is set to 0-2.
# On the RT kernel each IRQ's thread follows its IRQ's affinity.
# NVMe queue IRQs are "managed": the kernel refuses a write to their mask (and, with
# isolcpus=managed_irq on the command line, already keeps them off CPU 3). That refusal is
# reported, not an error; status shows the effective CPU.
#
#   irq-affinity.sh apply      set the masks (default)
#   irq-affinity.sh status     show the masks and counts of the IRQs this manages
#
# Roll back: systemctl disable --now irq-affinity.service, then write the saved
# smp_affinity_list values back (the rollback file made before the first apply, under
# /var/lib/trillium-base/rollback/), or reboot without the service (all IRQs 0-2).
set -eu

USB_IRQ_NAME=${USB_IRQ_NAME:-xhci-hcd:usb1}
USB_CPU=${USB_CPU:-2}
NET_CPU=${NET_CPU:-1}
NVME_IRQ_RE=${NVME_IRQ_RE:-^nvme[0-9]+q[0-9]+$}
NVME_CPU=${NVME_CPU:-0}
PCIE_LINE_RE=${PCIE_LINE_RE:-PCIe|brcm-pcie}
HOUSEKEEPING=${HOUSEKEEPING:-0-2}
AUDIO_CPU=${AUDIO_CPU:-3}

irqs_named() { # IRQ numbers whose /proc/interrupts line ends with a name matching $1 (ERE)
    awk -v re="$1" '$1 ~ /^[0-9]+:$/ && $NF ~ re { sub(":", "", $1); print $1 }' /proc/interrupts
}

irqs_line() { # IRQ numbers whose whole /proc/interrupts line matches $1 (ERE)
    awk -v re="$1" '$1 ~ /^[0-9]+:$/ && $0 ~ re { sub(":", "", $1); print $1 }' /proc/interrupts
}

set_irq() { # IRQ LIST
    f=/proc/irq/$1/smp_affinity_list
    [ -w "$f" ] || { echo "irq $1: no $f" >&2; return 0; }
    if echo "$2" > "$f" 2>/dev/null; then
        echo "irq $1 ($(awk -v n="$1:" '$1 == n { print $NF }' /proc/interrupts)) -> $(cat "$f")"
    else
        echo "irq $1: could not set $2 (kept $(cat "$f"), effective $(cat "/proc/irq/$1/effective_affinity_list" 2>/dev/null || echo '?'); managed IRQs cannot be moved)" >&2
    fi
}

has_cpu() { # LIST CPU: is CPU in the cpulist LIST?
    echo "$1" | tr ',' '\n' | while IFS=- read a b; do
        [ -n "$a" ] || continue
        [ -n "$b" ] || b=$a
        [ "$2" -ge "$a" ] && [ "$2" -le "$b" ] && echo yes
    done | grep -q yes
}

apply() {
    [ "$(id -u)" = 0 ] || { echo "irq-affinity: run as root" >&2; exit 1; }
    for i in $(irqs_named "^$USB_IRQ_NAME\$"); do set_irq "$i" "$USB_CPU"; done
    for i in $(irqs_named '^eth[0-9]+$'); do set_irq "$i" "$NET_CPU"; done
    for i in $(irqs_named "$NVME_IRQ_RE"); do set_irq "$i" "$NVME_CPU"; done
    for i in $(irqs_line "$PCIE_LINE_RE"); do set_irq "$i" "$HOUSEKEEPING"; done
    for d in /proc/irq/[0-9]*; do
        l=$(cat "$d/smp_affinity_list" 2>/dev/null) || continue
        if has_cpu "$l" "$AUDIO_CPU"; then
            echo "$HOUSEKEEPING" > "$d/smp_affinity_list" 2>/dev/null || true
        fi
    done
}

status() {
    ids=$( { irqs_named "^($USB_IRQ_NAME|eth[0-9]+)\$"; irqs_named "$NVME_IRQ_RE"; irqs_line "$PCIE_LINE_RE"; } | sort -un)
    for i in $ids; do
        echo "irq $i: $(awk -v n="$i:" '$1 == n { print $NF }' /proc/interrupts) mask $(cat /proc/irq/$i/smp_affinity_list) effective $(cat /proc/irq/$i/effective_affinity_list 2>/dev/null)"
    done
    grep -E "CPU0|$USB_IRQ_NAME|eth[0-9]|nvme[0-9]+q|PCIe|brcm-pcie" /proc/interrupts || true
}

case "${1:-apply}" in
    apply) apply ;;
    status) status ;;
    *) echo "usage: $0 [apply|status]" >&2; exit 2 ;;
esac
