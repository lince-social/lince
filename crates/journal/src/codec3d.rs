//! The encoding of a workspace's 3D records (J-24): materials, a placement's 3D record (a light's,
//! a terrain effect's, a model's or splat cloud's) and a workspace's lighting, each under tags of
//! its own in ops and snapshots, so files written before them read as they did.

use lince_scene::{
    InstanceSpec, LightKind, LightSpec, Lighting, MaterialSpec, Spatial, TerrainEffectSpec,
    TerrainPreset, Texture,
};

use crate::codec::{Codec, DecodeError, Decoded, Reader, Writer};

fn bad(what: &'static str, tag: u8) -> DecodeError {
    DecodeError::Tag { what, tag }
}

impl Codec for f64 {
    fn put(&self, w: &mut Writer<'_>) {
        w.f64(*self);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        r.f64()
    }
}

impl Codec for u32 {
    fn put(&self, w: &mut Writer<'_>) {
        w.u32(*self);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        r.u32()
    }
}

impl Codec for Texture {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            Texture::Plain => w.u8(0),
            Texture::Grain => w.u8(1),
            Texture::Tiles { grout } => {
                w.u8(2);
                w.f32(*grout);
            }
            Texture::Brushed => w.u8(3),
            Texture::Asset(id) => {
                w.u8(4);
                w.text(id);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            0 => Texture::Plain,
            1 => Texture::Grain,
            2 => Texture::Tiles { grout: r.f32()? },
            3 => Texture::Brushed,
            4 => Texture::Asset(r.text()?),
            tag => return Err(bad("texture", tag)),
        })
    }
}

impl Codec for MaterialSpec {
    fn put(&self, w: &mut Writer<'_>) {
        w.pid(self.pid);
        w.pid(self.workspace);
        w.bool(self.lit);
        w.put(&self.colour);
        w.put(&self.texture);
        w.put(&self.pattern_colour);
        w.f32(self.repeat);
        w.f32(self.roughness);
        w.f32(self.metallic);
        w.f32(self.emissive);
        w.bool(self.cast_shadows);
        w.bool(self.receive_shadows);
        w.bool(self.cutout);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(MaterialSpec {
            pid: r.pid()?,
            workspace: r.pid()?,
            lit: r.bool()?,
            colour: r.get()?,
            texture: r.get()?,
            pattern_colour: r.get()?,
            repeat: r.f32()?,
            roughness: r.f32()?,
            metallic: r.f32()?,
            emissive: r.f32()?,
            cast_shadows: r.bool()?,
            receive_shadows: r.bool()?,
            cutout: r.bool()?,
        })
    }
}

impl Codec for LightKind {
    fn put(&self, w: &mut Writer<'_>) {
        match *self {
            LightKind::Point => w.u8(0),
            LightKind::Spot { inner, outer } => {
                w.u8(1);
                w.f32(inner);
                w.f32(outer);
            }
            LightKind::Directional => w.u8(2),
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            0 => LightKind::Point,
            1 => LightKind::Spot {
                inner: r.f32()?,
                outer: r.f32()?,
            },
            2 => LightKind::Directional,
            tag => return Err(bad("light kind", tag)),
        })
    }
}

impl Codec for LightSpec {
    fn put(&self, w: &mut Writer<'_>) {
        w.put(&self.kind);
        w.put(&self.dir);
        w.put(&self.colour);
        w.f32(self.intensity);
        w.f32(self.range);
        w.put(&self.shadow);
        w.bool(self.enabled);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(LightSpec {
            kind: r.get()?,
            dir: r.get()?,
            colour: r.get()?,
            intensity: r.f32()?,
            range: r.f32()?,
            shadow: r.get()?,
            enabled: r.bool()?,
        })
    }
}

impl Codec for TerrainPreset {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            TerrainPreset::Hill => w.u8(0),
            TerrainPreset::Valley => w.u8(1),
            TerrainPreset::Slope => w.u8(2),
            TerrainPreset::Ring => w.u8(3),
            TerrainPreset::Formula(f) => {
                w.u8(4);
                w.text(f);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            0 => TerrainPreset::Hill,
            1 => TerrainPreset::Valley,
            2 => TerrainPreset::Slope,
            3 => TerrainPreset::Ring,
            4 => TerrainPreset::Formula(r.text()?),
            tag => return Err(bad("terrain preset", tag)),
        })
    }
}

impl Codec for TerrainEffectSpec {
    fn put(&self, w: &mut Writer<'_>) {
        w.text(&self.name);
        w.bool(self.enabled);
        w.put(&self.preset);
        w.f64(self.amplitude);
        w.f64(self.radii[0]);
        w.f64(self.radii[1]);
        w.f64(self.rotation);
        w.f64(self.falloff);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(TerrainEffectSpec {
            name: r.text()?,
            enabled: r.bool()?,
            preset: r.get()?,
            amplitude: r.f64()?,
            radii: [r.f64()?, r.f64()?],
            rotation: r.f64()?,
            falloff: r.f64()?,
        })
    }
}

impl Codec for InstanceSpec {
    fn put(&self, w: &mut Writer<'_>) {
        w.f32(self.scale);
        w.put(&self.budget);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(InstanceSpec {
            scale: r.f32()?,
            budget: r.get()?,
        })
    }
}

impl Codec for Spatial {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            Spatial::Light(l) => {
                w.u8(0);
                w.put(l);
            }
            Spatial::Terrain(t) => {
                w.u8(1);
                w.put(t);
            }
            Spatial::Instance(i) => {
                w.u8(2);
                w.put(i);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            0 => Spatial::Light(r.get()?),
            1 => Spatial::Terrain(r.get()?),
            2 => Spatial::Instance(r.get()?),
            tag => return Err(bad("3D record", tag)),
        })
    }
}

impl Codec for Lighting {
    fn put(&self, w: &mut Writer<'_>) {
        w.put(&self.ambient);
        w.f32(self.exposure_ev100);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Lighting {
            ambient: r.get()?,
            exposure_ev100: r.f32()?,
        })
    }
}
