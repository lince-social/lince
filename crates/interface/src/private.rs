use std::{fs::File, io, path::Path};

#[cfg(windows)]
use cap_primitives::fs as cap;
#[cfg(unix)]
use rustix::fs::{self, Mode, OFlags};

pub fn root(path: &Path) -> io::Result<File> {
    #[cfg(unix)]
    {
        Ok(fs::open(
            path,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?
        .into())
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        let dir = File::options()
            .read(true)
            .custom_flags(0x02000000 | 0x00200000)
            .open(path)?;
        let metadata = dir.metadata()?;
        if !metadata.is_dir() || metadata.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other("Expected an ordinary directory"));
        }
        Ok(dir)
    }
}

pub fn subdir(parent: &File, name: &str) -> io::Result<File> {
    #[cfg(unix)]
    {
        Ok(fs::openat(
            parent,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?
        .into())
    }
    #[cfg(windows)]
    cap::open_dir_nofollow(parent, Path::new(name))
}

pub fn create(parent: &File, name: &str, exclusive: bool) -> io::Result<File> {
    #[cfg(unix)]
    let result = fs::mkdirat(parent, name, Mode::RWXU).map_err(io::Error::from);
    #[cfg(windows)]
    let result = cap::create_dir(parent, Path::new(name), &cap::DirOptions::new());
    match result {
        Err(e) if !exclusive && e.kind() == io::ErrorKind::AlreadyExists => {}
        other => other?,
    }
    subdir(parent, name)
}

pub fn read(parent: &File, name: &str) -> io::Result<File> {
    #[cfg(unix)]
    {
        Ok(fs::openat(
            parent,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?
        .into())
    }
    #[cfg(windows)]
    open(parent, name, false)
}

#[cfg(windows)]
pub fn open(parent: &File, name: &str, edit: bool) -> io::Result<File> {
    let mut options = cap::OpenOptions::new();
    options
        .read(true)
        .write(edit)
        ._cap_fs_ext_follow(cap::FollowSymlinks::No);
    cap::open(parent, Path::new(name), &options)
}

pub fn replace(
    parent: &File,
    name: &str,
    temp: &str,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    replace_checked(parent, name, temp, write, || Ok(()))
}

pub fn replace_checked(
    parent: &File,
    name: &str,
    temp: &str,
    write: impl FnOnce(&mut File) -> io::Result<()>,
    check: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    #[cfg(unix)]
    let mut f = File::from(fs::openat(
        parent,
        temp,
        OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )?);
    #[cfg(windows)]
    let mut f = cap::open(
        parent,
        Path::new(temp),
        cap::OpenOptions::new().create_new(true).write(true),
    )?;
    let result = (|| {
        write(&mut f)?;
        f.sync_all()?;
        check()?;
        #[cfg(unix)]
        {
            fs::renameat(parent, temp, parent, name)?;
            parent.sync_all()
        }
        #[cfg(windows)]
        {
            drop(f);
            cap::rename(parent, Path::new(temp), parent, Path::new(name))
        }
    })();
    if result.is_err() {
        #[cfg(unix)]
        let _ = fs::unlinkat(parent, temp, fs::AtFlags::empty());
        #[cfg(windows)]
        let _ = cap::remove_file(parent, Path::new(temp));
    }
    result
}
