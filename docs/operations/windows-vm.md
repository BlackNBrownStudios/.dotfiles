# Windows 11 VM (libvirt + virt-manager)

A Windows 11 guest on the workstation for Windows-only work apps, first of all BrightAuthor classic (the older Windows-only build) publishing to BSNEE. The host side is the opt-in installer module `vm`; the Windows ISO, the install and the license are manual.

## Quick Setup

```bash
# Host side: packages, libvirtd, libvirt group, default NAT network, nodatacow image dir
~/.dotfiles/.local/src/installation_scripts/install.sh --only vm
# Log out and back in once so the libvirt group applies.

# Download the Windows 11 x64 ISO from https://www.microsoft.com/software-download/windows11
# and move it where the qemu user can read it (it cannot read ~/Downloads):
sudo mv ~/Downloads/Win11_*.iso /var/lib/libvirt/images/win11.iso

virt-install --connect qemu:///system \
  --name win11 --osinfo win11 \
  --memory 16384 --vcpus 8 --cpu host-passthrough \
  --boot uefi,firmware.feature0.name=secure-boot,firmware.feature0.enabled=yes \
  --tpm backend.type=emulator,backend.version=2.0,model=tpm-crb \
  --disk path=/var/lib/libvirt/images/win11.qcow2,size=128,format=qcow2,bus=virtio,cache=none,discard=unmap \
  --cdrom /var/lib/libvirt/images/win11.iso \
  --disk /usr/share/virtio/virtio-win.iso,device=cdrom \
  --network network=default,model=virtio \
  --graphics spice --video qxl \
  --noautoconsole
virt-manager   # open win11 and click through Windows setup
```

During Windows setup:

1. "Where do you want to install Windows?" shows no disk: Load driver, browse the virtio-win CD, pick `viostor\w11\amd64`.
2. There is no network yet (the NIC is virtio too). Choose "I don't have internet"; if setup hides that option, press Shift+F10 and run `start ms-cxh:localonly` to make a local account.
3. Once on the desktop, run `virtio-win-guest-tools.exe` from the virtio-win CD. It installs the network, display (QXL) and balloon drivers plus the SPICE agent (clipboard sharing, auto-resize).
4. Install BrightAuthor classic and sign in to BSNEE.

## Packages

| Package | Purpose |
| --- | --- |
| qemu-full | The hypervisor (KVM) |
| edk2-ovmf | UEFI firmware with Secure Boot, required by Windows 11 |
| libvirt, dnsmasq | VM manager daemon; dnsmasq serves DHCP and DNS on the NAT network |
| virt-manager, virt-install | GUI and CLI to create and run VMs |
| swtpm | Software TPM 2.0, required by Windows 11 |
| virtio-win (AUR) | Windows drivers for virtio disk, network and display; ISO at `/usr/share/virtio/virtio-win.iso` |

## Configuration

| What | Value | Why |
| --- | --- | --- |
| Connection | `qemu:///system` | System VMs get the NAT network and survive logout |
| Group | user in `libvirt` | virt-manager connects without sudo |
| Network | `default` NAT, autostarted | The guest reaches the internet and BSNEE over HTTPS; no LAN address |
| Image dir | `/var/lib/libvirt/images`, `chattr +C` on btrfs | Copy-on-write fragments a qcow2 image badly under VM writes |
| VM size | 8 vCPU, 16 GB RAM, 128 GB thin qcow2 | Plenty for BrightAuthor and Office-type apps. Change with `virsh setvcpus` / `setmaxmem` or in virt-manager |
| Autostart | off | The VM takes RAM and CPU only when started by hand |

Windows runs unactivated with a watermark until a license key is entered under Settings > Activation.

### Publishing to players on the LAN

NAT is enough for BSNEE. To publish from BrightAuthor straight to players on the local network, the guest needs a LAN address: in virt-manager, set the NIC's network source to "Macvtap device" on the host's wired interface, mode Bridge. With macvtap the host and guest cannot reach each other directly (the LAN still can); use a host bridge instead if that matters.

### Games

Try Steam/Proton on the host first (ProtonDB lists each game). Battle.net and World of Warcraft run on the host: [battlenet.md](battlenet.md). Games that only fail on Linux because of kernel anti-cheat usually also refuse to run in a VM. GPU passthrough of the RTX 4060 Ti would take `ask-local` down while the VM runs (that card serves `llama-server`, [local-llm.md](local-llm.md)), so it is not set up here.

## Troubleshooting

| Symptom | Fix |
| --- | --- |
| virt-manager asks for a password or shows no connection | Log out and back in after the group change; check `id -nG` lists `libvirt` |
| `network 'default' is not active` | `sudo virsh net-start default`; `sudo virsh net-autostart default` |
| Guest has no internet but the NIC is up | Docker's iptables FORWARD drop can block libvirt NAT: `sudo iptables -I DOCKER-USER -i virbr0 -j ACCEPT; sudo iptables -I DOCKER-USER -o virbr0 -j ACCEPT`. Docker must be running (it owns that chain), and the rules last until reboot or a Docker restart; to keep them, add them to the firewall's saved rules (`iptables-save`) |
| `Permission denied` opening the ISO | Move it under `/var/lib/libvirt/images`; the qemu user cannot read your home |
| Windows setup says the PC cannot run Windows 11 | The domain lacks TPM or Secure Boot; check `virsh dumpxml win11` has `<tpm` and `secure='yes'` on the loader |
| Screen does not resize, no shared clipboard | Install `virtio-win-guest-tools.exe` in the guest |

## Installation Script

`setup_windows_vm()` in [install_arch.sh](../../.local/src/installation_scripts/linux/install_arch.sh), module `vm` (opt-in: `install.sh --with vm` or `--only vm`). Every step checks first, so it is safe to re-run; it stops with the missing package names if an install failed.
