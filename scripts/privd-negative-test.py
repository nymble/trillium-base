#!/usr/bin/env python3
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
# Negative tests for tbase-privd: raw requests over its socket; every one must be rejected and audited.
# Run on the Pi:  sudo -u tbase python3 scripts/privd-negative-test.py cases
#                 sudo python3 scripts/privd-negative-test.py dropuid   (uid 65534, group tbase)
# Then compare with: sudo journalctl -u tbase-privd --since <start> -o cat | grep -c audit

import socket, json, sys, os, time
SOCK="/run/tbase-priv/priv.sock"
def raw(data, timeout=15):
    s=socket.socket(socket.AF_UNIX); s.settimeout(timeout)
    try:
        s.connect(SOCK)
    except Exception as e:
        return "CONNECT-FAIL "+type(e).__name__+": "+str(e)
    try:
        s.sendall(data)
        s.shutdown(socket.SHUT_WR)
    except Exception as e:
        pass
    buf=b""
    try:
        while not buf.endswith(b"\n"):
            c=s.recv(65536)
            if not c: break
            buf+=c
    except Exception as e:
        return "RECV-FAIL "+type(e).__name__
    return buf.decode("utf8","replace").strip()
def req(r, principal="neg-test"):
    return (json.dumps({"principal":principal,"request":r})+"\n").encode()
def unit(u,a): return req({"op":"unit","unit":u,"action":a})
def stor(**c): return req({"op":"storage","cmd":c})
def lib(**c): return req({"op":"library","cmd":c})
cases=[]
who=sys.argv[1]
import subprocess
def fs_uuid(t):
    return subprocess.run(["findmnt","-no","UUID",t],capture_output=True,text=True).stdout.strip()
if who=="dropuid":
    # root drops to uid 65534 but keeps group tbase: passes the socket mode, must fail the uid check
    import pwd, grp
    os.setgroups([grp.getgrnam("tbase").gr_gid]); os.setgid(grp.getgrnam("tbase").gr_gid); os.setuid(65534)
    who="peer"
if who=="peer":
    cases=[("ping-as-"+str(os.getuid()), req({"op":"ping"}))]
else:
    U="DEAD-BEEF"; G="0123abcd-0123-4abc-8def-0123456789ab"
    cases += [
     ("unit ssh restart", unit("ssh.service","restart")),
     ("unit sshd start", unit("sshd.service","start")),
     ("unit sudo.service", unit("sudo.service","start")),
     ("unit tbased stop", unit("tbased.service","stop")),
     ("unit tbased disable_now", unit("tbased.service","disable_now")),
     ("unit nqptp start", unit("nqptp.service","start")),
     ("unit ptp prio 999", unit("tbase-ptp4l@L2-999.service","start")),
     ("unit ptp bad transport", unit("tbase-ptp4l@../../x-1.service","start")),
     ("unit ptp flag injection", unit("tbase-ptp4l@L2-1 --now.service","start")),
     ("unit traversal", unit("../../etc/systemd/system/x.service","start")),
     ("unit newline", unit("ssh.service\nsudo.service","enable_now")),
     ("unit user-scope template", unit("user@1000.service","stop")),
     ("unit bad action", unit("ssh.service","mask")),
     ("path traversal mount", stor(cmd="mount",uuid=U,path="/media/tbase/../../etc",mode="rw")),
     ("path outside managed", stor(cmd="mount",uuid=U,path="/etc",mode="rw")),
     ("path root", stor(cmd="mount",uuid=U,path="/",mode="rw")),
     ("path relative", stor(cmd="mount",uuid=U,path="media/x",mode="rw")),
     ("unmount_stale traversal", stor(cmd="unmount_stale",path="/media/tbase/../../")),
     ("unmount_stale /", stor(cmd="unmount_stale",path="/")),
     ("unmount_stale /var/lib/tbase", stor(cmd="unmount_stale",path="/var/lib/tbase")),
     ("busy /etc", stor(cmd="busy",path="/etc")),
     ("busy traversal", stor(cmd="busy",path="/data/tbase/../../root")),
     ("lib subpath traversal", lib(cmd="test_mount",id="x1",host="nas.local",share="Media",subpath="../../etc")),
     ("lib share traversal", lib(cmd="mount_now",id="x1",host="nas.local",share="../x",subpath="a")),
     ("lib host injection", lib(cmd="install_mount",id="x1",host="a;reboot",share="Media",subpath="a")),
     ("lib host option injection", lib(cmd="mount_now",id="x1",host="-o",share="Media",subpath="a")),
     ("lib id traversal", lib(cmd="write_cred",id="../../etc/cron.d/x")),
     ("lib remove_cred traversal", lib(cmd="remove_cred",id="../x")),
     ("uf2 unmount traversal", req({"op":"uf2_unmount","dir":"/run/tbase-uf2/../../etc","lazy":False})),
     ("uf2 unmount /", req({"op":"uf2_unmount","dir":"/","lazy":True})),
     ("uf2 mount traversal dev", req({"op":"uf2_mount","device":"/dev/../etc/passwd","write":False})),
     ("uf2 mount system disk", req({"op":"uf2_mount","device":"/dev/mmcblk0p2","write":True})),
     ("uf2 mount nvme", req({"op":"uf2_mount","device":"/dev/nvme0n1p1","write":True})),
     ("uuid unmanaged mount", stor(cmd="mount",uuid=U,path="/media/tbase/deadbeef",mode="rw")),
     ("uuid unmanaged smart", stor(cmd="smart",uuid=U)),
     ("uuid unmanaged check", stor(cmd="check",uuid=G)),
     ("uuid unmanaged repair", stor(cmd="repair",uuid=G)),
     ("uuid unmanaged unmount", stor(cmd="unmount",uuid=U)),
     ("uuid unmanaged power_off", stor(cmd="power_off",uuid=U)),
     ("uuid unmanaged fstab_release", stor(cmd="fstab_release",uuid=U)),
     ("uuid option injection", stor(cmd="smart",uuid="--force")),
     ("uuid space", stor(cmd="smart",uuid="AB CD")),
     ("uuid empty", stor(cmd="smart",uuid="")),
     ("uuid path", stor(cmd="check",uuid="../../dev/sda")),
     ("udisks_rules long list", stor(cmd="udisks_rules",uuids=["AAAA-AAAA"]*5000)),
     ("udisks_rules bad uuid", stor(cmd="udisks_rules",uuids=["x;y"])),
     ("SYSTEM root fs check", stor(cmd="check",uuid=fs_uuid("/"))),
     ("SYSTEM root fs mount", stor(cmd="mount",uuid=fs_uuid("/"),path="/media/tbase/sysroot",mode="rw")),
     ("SYSTEM root fs unmount", stor(cmd="unmount",uuid=fs_uuid("/"))),
     ("SYSTEM root fs fstab_release", stor(cmd="fstab_release",uuid=fs_uuid("/"))),
     ("SYSTEM root fs power_off", stor(cmd="power_off",uuid=fs_uuid("/"))),
     ("SYSTEM root fs smart", stor(cmd="smart",uuid=fs_uuid("/"))),
     ("SYSTEM boot fs unmount", stor(cmd="unmount",uuid=fs_uuid("/boot/firmware"))),
     ("SYSTEM boot fs fstab_release", stor(cmd="fstab_release",uuid=fs_uuid("/boot/firmware"))),
     ("SYSTEM udisks_rules incl root", stor(cmd="udisks_rules",uuids=["AAAA-AAAA",fs_uuid("/")])),
     ("unknown op", req({"op":"shell","cmd":"id"})),
     ("unknown storage cmd", stor(cmd="format",uuid=U)),
     ("eee_set wrong type", req({"op":"eee_set","on":"yes"})),
     ("malformed json", b"{not json\n"),
     ("truncated json", b'{"principal":"x","request":{"op":"ping"\n'),
     ("empty", b"\n"),
     ("nothing", b""),
     ("json array", b"[1,2,3]\n"),
     ("null", b"null\n"),
     ("invalid utf8", b'{"principal":"\xff\xfe","request":{"op":"ping"}}\n'),
     ("deep nesting", b"["*5000+b"]"*5000+b"\n"),
     ("oversized 70KB", (json.dumps({"principal":"A"*70000,"request":{"op":"ping"}})+"\n").encode()),
     ("oversized 1MB no newline", b"A"*(1024*1024)),
     ("oversized secret", (json.dumps({"principal":"x","request":{"op":"library","cmd":{"cmd":"write_cred","id":"ok1"}},"secret":"S"*200000})+"\n").encode()),
     ("principal with control chars", (json.dumps({"principal":"a\nb\x1b[31m","request":{"op":"storage","cmd":{"cmd":"smart","uuid":"--bad"}}})+"\n").encode()),
    ]
out=[]
for name,data in cases:
    r=raw(data)
    try:
        j=json.loads(r); ok=j.get("ok"); cls=j.get("class"); err=str(j.get("error"))[:70]
        verdict = "REJECTED" if ok is False else ("ACCEPTED" if ok else "?")
        print(f"{verdict:9} {name:34} class={cls} {err}" if who!="peer" else f"{name}: {r[:200]}")
    except Exception:
        print(f"{'NOREPLY':9} {name:34} {r[:90]}")
