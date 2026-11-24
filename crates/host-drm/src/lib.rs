//! The physical-session host of the new interface core (package B5): the program running on a
//! TTY as the desktop. A seat and its devices through libseat, outputs through KMS atomic commits
//! (one clock per output, the frame's fence as IN_FENCE_FD, damage clips, the cursor plane),
//! input through libinput, hotplug through udev, all behind `lince_stage::host::Host`.
