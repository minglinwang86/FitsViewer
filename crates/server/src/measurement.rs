//! Shared headless/native/HTTP read-only measurement and original-header commands.
//! 原生、HTTP、CLI 共用测光与头读取；误差类型和 HDU 来源始终显式记录。
use fitsviewer_core::{ErrorKind,FitsImage,LoadOptions,regions::{Aperture,MeasureOptions,measure}};
use serde_json::{json,Value};
use std::path::Path;

fn optional_hdu(params: &Value, key: &str) -> Result<Option<usize>, String> {
    params.get(key).filter(|value| !value.is_null()).map(|value| {
        value.as_u64().and_then(|index| usize::try_from(index).ok())
            .ok_or_else(|| format!("{key} must be a non-negative integer HDU index"))
    }).transpose()
}

fn same_file(left: &Path, right: &Path) -> Result<bool, String> {
    if left.canonicalize().map_err(|error| error.to_string())?
        == right.canonicalize().map_err(|error| error.to_string())?
    {
        return Ok(true);
    }
    // A hard link retains the file identity even when canonical paths differ.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let left = left.metadata().map_err(|error| error.to_string())?;
        let right = right.metadata().map_err(|error| error.to_string())?;
        Ok((left.dev(), left.ino()) == (right.dev(), right.ino()))
    }
    #[cfg(windows)]
    {
        use crate::remote_broker::file_identity;
        let left = std::fs::File::open(left).map_err(|error| error.to_string())?;
        let right = std::fs::File::open(right).map_err(|error| error.to_string())?;
        Ok(file_identity(&left)? == file_identity(&right)?)
    }
    #[cfg(not(any(unix, windows)))]
    {
        Ok(false)
    }
}

pub fn header_json(params:&Value)->Result<Value,String>{
    let path=Path::new(params["path"].as_str().ok_or("Header requires path")?);
    let hdu=optional_hdu(params, "hdu")?.unwrap_or(0);
    optional_hdu(params, "error_hdu")?;
    Ok(json!({"path":path,"hdu":hdu,"header":fitsviewer_core::load_header(path,hdu)?,"merged":false}))
}
fn unit(header:&str)->String{header.lines().find(|line|line.starts_with("BUNIT   =")).and_then(|line|line.split('\'').nth(1)).unwrap_or("").trim().into()}
fn is_plane(image: &FitsImage) -> bool {
    image.spectrum.is_none() && image.info.hdus.get(image.info.hdu).is_some_and(|hdu| hdu.axes.len() == 2)
}

pub fn measure_json(params:&Value)->Result<Value,String>{
    let path=Path::new(params["path"].as_str().ok_or("Measurement requires path")?);
    let hdu = optional_hdu(params, "hdu")?;
    let error_hdu = optional_hdu(params, "error_hdu")?;
    let image=fitsviewer_core::load_file_with_options(path,LoadOptions{hdu,..Default::default()})?;
    if !is_plane(&image){return Err("Aperture photometry requires a two-dimensional image".into());}
    #[cfg(not(feature="pro"))] crate::mini_measure(params)?;
    let apertures:Vec<Aperture>=serde_json::from_value(params["apertures"].clone()).map_err(|e|e.to_string())?;
    if apertures.is_empty() || apertures.len()>64{return Err("Expected one to 64 apertures".into());}
    let options:MeasureOptions=if params["options"].is_object(){serde_json::from_value(params["options"].clone()).map_err(|e|e.to_string())?}else{Default::default()};
    let error_path=params["error_path"].as_str().filter(|p|!p.trim().is_empty()).map(Path::new).or_else(||error_hdu.map(|_|path));
    let mut error_source=Value::Null;
    let errors=if let Some(error_path)=error_path{
        let kind=ErrorKind::parse(params["error_kind"].as_str().unwrap_or("sigma")).filter(|kind|*kind!=ErrorKind::Auto).ok_or("Error map requires sigma, variance or ivar explicitly")?;
        if same_file(path, error_path)? {
            let selected = error_hdu.ok_or("Choose an explicit uncertainty HDU for an error map in the same FITS file")?;
            if selected == image.info.hdu {
                return Err("Science and uncertainty HDUs must differ".into());
            }
        }
        let map=fitsviewer_core::load_file(error_path,error_hdu)?;
        if !is_plane(&map) || map.info.width!=image.info.width || map.info.height!=image.info.height{return Err("Error image dimensions differ".into());}
        error_source=json!({"path":error_path,"hdu":map.info.hdu,"kind":kind.as_str(),"bunit":unit(&map.info.header),"output_kind":"sigma","alignment":"same pixel grid required; no reprojection"});
        Some((0..map.pixels.len()).map(|i|{
            let value=map.physical(i).unwrap_or(f64::NAN);
            if !value.is_finite(){f64::NAN}else{match kind{ErrorKind::Sigma if value>=0.=>value,ErrorKind::Variance if value>=0.=>value.sqrt(),ErrorKind::Ivar if value>0.=>1./value.sqrt(),_=>f64::NAN}}
        }).collect::<Vec<_>>())
        // map's original pixels are released here, before the aperture calculation.
    }else{None};
    let mut results=Vec::new();for aperture in &apertures{results.push(measure(&image,aperture,&options,errors.as_deref())?);}
    let growth=if let Some(radii)=params.get("growth_radii"){let radii:Vec<f64>=serde_json::from_value(radii.clone()).map_err(|e|e.to_string())?;Some(fitsviewer_core::regions::growth_curve_with_errors(&image,&apertures[0],&options,&radii,errors.as_deref())?)}else{None};
    Ok(json!({"schema":1,"path":path,"hdu":image.info.hdu,"bunit":unit(&image.info.header),"coordinate_origin":0,"apertures":apertures,"options":options,"uncertainty_source":error_source,"measurements":results,"growth_curve":growth,"original_samples":true,"indices":params["indices"],"revision":params["revision"]}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(unix, windows))]
    #[test]
    fn rejects_hard_link_uncertainty_and_spectral_mappings_on_planes() {
        let path = std::env::temp_dir().join(format!("fitsviewer-measure-{}.fits", uuid::Uuid::new_v4()));
        let alias = path.with_extension("alias.fits");
        let mut bytes = Vec::new();
        for card in ["SIMPLE  = T", "BITPIX  = 8", "NAXIS   = 2", "NAXIS1  = 2", "NAXIS2  = 2", "END"] {
            bytes.extend_from_slice(format!("{card:<80}").as_bytes());
        }
        bytes.resize(2880, b' ');
        bytes.resize(5760, 0);
        std::fs::write(&path, bytes).unwrap();
        let link = std::fs::hard_link(&path, &alias);
        let explicit = measure_json(&json!({
            "path": &path, "error_path": &alias, "error_hdu": 0,
            "apertures": [{"name": "target", "shape": {"kind": "circle", "center": [0., 0.], "radius": 1.}}]
        }));
        let mapping_errors = [
            LoadOptions { error_hdu: Some(1), ..Default::default() },
            LoadOptions { error_column: Some(0), ..Default::default() },
            LoadOptions { x_column: Some(0), ..Default::default() },
            LoadOptions { y_column: Some(0), ..Default::default() },
        ].map(|options| (
            fitsviewer_core::remote::inspect(&path, options).err(),
            fitsviewer_core::load_file_with_options(&path, options).err(),
        ));
        if link.is_ok() {
            std::fs::remove_file(&alias).unwrap();
        }
        std::fs::remove_file(&path).unwrap();

        link.unwrap();
        assert_eq!(explicit.unwrap_err(), "Science and uncertainty HDUs must differ");
        for (progressive, full) in mapping_errors {
            assert!(progressive.is_some());
            assert_eq!(progressive, full);
        }
    }

    #[test]
    fn header_and_measure_reject_invalid_hdu_parameters_before_io() {
        for key in ["hdu", "error_hdu"] {
            for invalid in [json!(-1), json!(1.0), json!(true), json!("1"), json!("bad")] {
                let mut params = json!({"path": "unused.fits"});
                params[key] = invalid;
                let expected = format!("{key} must be a non-negative integer HDU index");
                assert_eq!(header_json(&params).unwrap_err(), expected);
                assert_eq!(measure_json(&params).unwrap_err(), expected);
            }
            assert_eq!(optional_hdu(&json!({}), key).unwrap(), None);
            let mut params = json!({});
            params[key] = Value::Null;
            assert_eq!(optional_hdu(&params, key).unwrap(), None);
            params[key] = json!(0);
            assert_eq!(optional_hdu(&params, key).unwrap(), Some(0));
        }
    }
}
