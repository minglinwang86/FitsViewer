use super::*;
use fitsrs::card::{Card, Value as CardValue};
use fitsrs::hdu::header::ValueMap;
use fitsrs::{Fits, Pixels, HDU};
use std::{fmt::Debug, io::{BufReader, Cursor, Read, Seek, SeekFrom}, path::Path};

#[path = "spectral_reader.rs"]
mod spectral;
#[path = "compressed_reader.rs"]
mod compressed;

pub fn load_file(path: &Path, hdu: Option<usize>) -> Result<FitsImage, String> {
    load_file_with_options(path, LoadOptions { hdu, ..Default::default() })
}

pub fn load_file_with_options(path: &Path, options: LoadOptions) -> Result<FitsImage, String> {
    std::panic::catch_unwind(|| load_inner(path, options))
        .unwrap_or_else(|_| Err("FITS parser rejected malformed or unsupported input".into()))
}

/// Read one original FITS header independently of whether its HDU is viewable.
/// 独立读取指定 HDU 原始头，包括无图像的 primary；不合并或改写头卡。
pub fn load_header(path: &Path, hdu: usize) -> Result<String, String> {
    std::panic::catch_unwind(|| {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let size=file.metadata().map_err(|e|e.to_string())?.len();
        let mut reader = BufReader::new(file);
        let mut magic = [0; 2];
        reader.read_exact(&mut magic).map_err(|e| e.to_string())?;
        reader.rewind().map_err(|e| e.to_string())?;
        if magic == [0x1f, 0x8b] {
            if size>MAX_FILE_BYTES{return Err("Compressed file exceeds the 512 MiB input limit".into());}
            let mut bytes = Vec::new();
            flate2::read::MultiGzDecoder::new(reader).take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            if bytes.len() as u64 > MAX_FILE_BYTES { return Err("Decoded input exceeds the size limit".into()); }
            header_from_reader(Cursor::new(bytes), hdu)
        } else { header_from_reader(reader, hdu) }
    }).unwrap_or_else(|_| Err("FITS parser rejected malformed or unsupported header input".into()))
}
/// Optional offline browser input, separately bounded to 64 MiB including decompression.
/// 离线浏览器入口：输入及解压后数据均限制为 64 MiB。
pub fn load_bytes_with_options(bytes:&[u8],name:&str,options:LoadOptions)->Result<FitsImage,String>{
    std::panic::catch_unwind(||{
        spectral::validate_error_options(options)?;
        let limit=64*1024*1024;if bytes.len()>limit{return Err("Offline input exceeds 64 MiB".into());}
        let path=Path::new(name);let suffix=name.to_lowercase();
        let text=[".txt",".dat",".csv",".ascii"].iter().any(|s|suffix.ends_with(s) || suffix.ends_with(&format!("{s}.gz")));
        if bytes.starts_with(&[0x1f,0x8b]){let mut decoded=Vec::new();flate2::read::MultiGzDecoder::new(Cursor::new(bytes)).take(limit as u64+1).read_to_end(&mut decoded).map_err(|e|e.to_string())?;if decoded.len()>limit{return Err("Offline decoded input exceeds 64 MiB".into());}if text{spectral::read_text(&decoded,path,options)}else{load_reader(Cursor::new(decoded),path,options)}}
        else if text{spectral::read_text(bytes,path,options)}else{load_reader(Cursor::new(bytes),path,options)}
    }).unwrap_or_else(|_|Err("FITS parser rejected malformed offline input".into()))
}

fn load_inner(path: &Path, options: LoadOptions) -> Result<FitsImage, String> {
    spectral::validate_error_options(options)?;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > MAX_FILE_BYTES {
        return Err("File exceeds the 512 MiB input limit".into());
    }
    let mut reader = BufReader::new(file);
    let mut magic = [0; 2];
    reader.read_exact(&mut magic).map_err(|e| e.to_string())?;
    reader.rewind().map_err(|e| e.to_string())?;
    let suffix = path.to_string_lossy().to_lowercase();
    let text = [".txt", ".dat", ".csv", ".ascii"].iter().any(|s| suffix.ends_with(s) || suffix.ends_with(&format!("{s}.gz")));
    if magic == [0x1f, 0x8b] || text {
        let mut bytes = Vec::new();
        let limit = if text { 32 * 1024 * 1024 } else { MAX_FILE_BYTES };
        let mut input: Box<dyn Read> = if magic == [0x1f, 0x8b] {
            Box::new(flate2::read::MultiGzDecoder::new(reader))
        } else { Box::new(reader) };
        input.by_ref().take(limit + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > limit { return Err("Decoded input exceeds the size limit".into()); }
        if text { spectral::read_text(&bytes, path, options) }
        else { load_reader(Cursor::new(bytes), path, options) }
    } else { load_reader(reader, path, options) }
}

// Preserve quoted units containing '/', rather than treating them as comments.
// 保留单位中的斜杠，避免将其错误地解释为 FITS 注释。
pub(super) fn card(header: &str, key: &str) -> Option<String> {
    let line = header.lines().find(|s| s.get(..8).is_some_and(|v| v.trim() == key))?;
    if line.as_bytes().get(8) != Some(&b'=') { return None; }
    let value = line.get(10..)?.trim();
    if let Some(value) = value.strip_prefix('\'') {
        let mut out = String::new();
        let mut chars = value.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\'' { if chars.peek() == Some(&'\'') { chars.next(); } else { break; } }
            out.push(c);
        }
        Some(out.trim_end().to_string())
    } else { Some(value.split('/').next()?.trim().to_string()) }
}
pub(super) fn number(header: &str, key: &str, default: f64) -> Result<f64, String> {
    match card(header, key) {
        Some(v) => v.replace(['D','d'], "E").parse().map_err(|_| format!("Invalid {key}")),
        None => Ok(default),
    }
}

fn read_header_range<R: Read + Seek>(reader: &mut R, start: u64, stop: u64) -> Result<String, String> {
    let length = stop.checked_sub(start).ok_or("Invalid header offset")?;
    if length > 1024 * 1024 { return Err("Header exceeds 1 MiB".into()); }
    reader.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
    let mut header = vec![0; length as usize];
    reader.read_exact(&mut header).map_err(|e| e.to_string())?;
    Ok(header.chunks_exact(80).map(|b| String::from_utf8_lossy(b).trim_end().to_string())
        .take_while(|s| s != "END").collect::<Vec<_>>().join("\n"))
}

fn padded_data_end(start: u64, size: u64) -> Result<u64, String> {
    let padded = size.div_ceil(2880).checked_mul(2880).ok_or("FITS data size overflow")?;
    start.checked_add(padded).ok_or_else(|| "FITS offsets overflow".into())
}

fn checked_data_size(header: &ValueMap) -> Result<u64, String> {
    let unsigned = |key: &str| header.get_parsed::<u64>(key).map_err(|error| error.to_string());
    let axes = unsigned("NAXIS")?;
    if axes > 999 {
        return Err("Invalid FITS axis count".into());
    }
    let mut elements = u64::from(axes != 0);
    for axis in 1..=axes {
        elements = elements.checked_mul(unsigned(&format!("NAXIS{axis}"))?)
            .ok_or("FITS data size overflow")?;
    }
    let parameters = header.get_parsed::<Option<u64>>("PCOUNT").map_err(|error| error.to_string())?.unwrap_or(0);
    let groups = header.get_parsed::<Option<u64>>("GCOUNT").map_err(|error| error.to_string())?.unwrap_or(1);
    let bitpix = header.get_parsed::<i32>("BITPIX").map_err(|error| error.to_string())?;
    let width = u64::from(bitpix.unsigned_abs() / 8);
    if header.get_parsed::<bool>("GROUPS").unwrap_or(false) {
        return Err("FITS random groups are unsupported".into());
    }
    elements.checked_add(parameters)
        .and_then(|elements| elements.checked_mul(groups))
        .and_then(|elements| elements.checked_mul(width))
        .ok_or_else(|| "FITS data size overflow".into())
}

/// Validate every HDU's padded extent against the length of the opened file.
/// The caller can rewind and copy that same handle after validation.
#[cfg(not(target_arch = "wasm32"))]
pub fn validate_fits_file(file: &mut std::fs::File) -> Result<(), String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let length = file.metadata().map_err(|error| error.to_string())?.len();
        if length == 0 || !length.is_multiple_of(2880) {
            return Err("FITS product is not aligned to 2880-byte blocks".into());
        }
        file.rewind().map_err(|error| error.to_string())?;
        let mut offset = 0;
        for (index, hdu) in Fits::from_reader(BufReader::new(&mut *file)).enumerate() {
            if index >= 4096 {
                return Err("Too many HDUs".into());
            }
            let hdu = hdu.map_err(|error| error.to_string())?;
            let start = hdu.get_data_unit_byte_offset();
            if start <= offset || start > length || !start.is_multiple_of(2880) {
                return Err(format!("HDU {index} has an invalid FITS header boundary"));
            }
            let size = match &hdu {
                HDU::Primary(h) | HDU::XImage(h) => checked_data_size(h.get_header())?,
                HDU::XBinaryTable(h) => checked_data_size(h.get_header())?,
                HDU::XASCIITable(h) => checked_data_size(h.get_header())?,
            };
            if hdu.get_data_unit_byte_size() != size {
                return Err(format!("HDU {index} has an unsupported FITS data layout"));
            }
            offset = padded_data_end(start, size)?;
            if offset > length {
                return Err(format!("HDU {index} has truncated FITS data or padding"));
            }
            if offset == length {
                return Ok(());
            }
        }
        Err("Truncated FITS header or trailing FITS data".into())
    }))
    .unwrap_or_else(|_| Err("FITS parser rejected malformed HDU structure".into()))
}

fn header_from_reader<R: Read + Seek + Debug>(mut reader: R, selected: usize) -> Result<String, String> {
    if selected >= 4096 { return Err("HDU index exceeds the 4096 HDU limit".into()); }
    let mut end = 0_u64;
    let mut bounds = None;
    {
        let mut fits = Fits::from_reader(&mut reader);
        for (index, hdu) in (&mut fits).enumerate() {
            let hdu = hdu.map_err(|e| e.to_string())?;
            let (start, size) = match &hdu {
                HDU::Primary(h) | HDU::XImage(h) => (h.get_data_unit_byte_offset(), h.get_data_unit_byte_size()),
                HDU::XBinaryTable(h) => (h.get_data_unit_byte_offset(), h.get_data_unit_byte_size()),
                HDU::XASCIITable(h) => (h.get_data_unit_byte_offset(), h.get_data_unit_byte_size()),
            };
            if start.checked_sub(end).ok_or("Invalid header offset")? > 1024 * 1024 { return Err("Header exceeds 1 MiB".into()); }
            if index == selected { bounds = Some((end, start)); break; }
            end = padded_data_end(start, size)?;
        }
    }
    let (start, stop) = bounds.ok_or("HDU index is out of bounds")?;
    read_header_range(&mut reader, start, stop)
}

fn load_reader<R: Read + Seek + Debug>(mut reader: R, path: &Path, options: LoadOptions) -> Result<FitsImage, String> {
    spectral::validate_error_options(options)?;
    // Two calls with the same concrete reader type avoid recursive generic
    // instantiation while retaining one source stream for same-file errors.
    // 两次调用保持相同 reader 类型，避免递归泛型单态化；误差仍来自同一文件。
    let mut image = read_selected(&mut reader, path, options)?;
    if let Some(error_hdu) = options.error_hdu {
        let source_one_dimensional = image.info.hdus[image.info.hdu].axes.len() == 1;
        if !source_one_dimensional || image.spectrum.is_none() {
            return Err(UNCERTAINTY_HDU_REQUIRES_VECTOR.into());
        }
        if error_hdu == image.info.hdu { return Err("The uncertainty HDU must differ from the flux HDU".into()); }
        reader.rewind().map_err(|e| e.to_string())?;
        let uncertainty = read_selected(&mut reader, path, LoadOptions { hdu: Some(error_hdu), ..Default::default() })?;
        if uncertainty.info.hdus[error_hdu].axes.len() != 1 || uncertainty.info.width != image.info.width || uncertainty.info.height != 1 {
            return Err("Uncertainty HDU must be a one-dimensional vector matching the source spectrum".into());
        }
        let name = card(&uncertainty.info.header, "EXTNAME").unwrap_or_default();
        let kind = spectral::resolve_error_kind(options.error_kind, &name)?;
        let errors = (0..uncertainty.pixels.len()).map(|i| spectral::to_sigma(uncertainty.physical(i).unwrap_or(f64::NAN), kind)).collect();
        image.spectrum.as_mut().unwrap().error = Some(errors);
        let metadata = image.info.spectrum.as_mut().unwrap();
        metadata.error_hdu = Some(error_hdu);
        metadata.uncertainty_kind = spectral::error_label(kind).into();
        metadata.note.push_str(&format!("; uncertainty HDU {error_hdu} ({name}) interpreted as {}, stored as sigma", spectral::error_label(kind)));
    }
    Ok(image)
}

pub(crate) struct Metadata {
    pub info: ImageInfo,
    pub summary: HduInfo,
    pub data_start: u64,
    pub data_size: u64,
}

const UNCERTAINTY_HDU_REQUIRES_VECTOR: &str =
    "An uncertainty HDU can only accompany a one-dimensional FITS image spectrum";

pub(crate) fn validate_image_options(summary: &HduInfo, options: LoadOptions) -> Result<(), String> {
    if options.error_column.is_some() && summary.kind != "Table spectrum" {
        return Err("Uncertainty column selection requires a table or text spectrum; choose an uncertainty HDU for a one-dimensional image".into());
    }
    if summary.axes.len() == 2 {
        if options.error_hdu.is_some() {
            return Err(UNCERTAINTY_HDU_REQUIRES_VECTOR.into());
        }
        if options.x_column.is_some() || options.y_column.is_some() {
            return Err("X/Y column selection requires a table or text spectrum".into());
        }
    }
    Ok(())
}

// Keep these header-only codec, storage type and mask checks aligned with
// compressed_reader::read_inner, which has no standalone support predicate.
fn compression_rejection<'a>(cards: impl Iterator<Item = &'a Card>, bitpix: i32) -> Option<String> {
    let mut codec_card = None;
    let mut has_mask = false;
    for card in cards {
        if let Card::Value { name, value } = card {
            match name.as_str() {
                "ZCMPTYPE" if codec_card.is_none() => codec_card = Some(value),
                "ZMASKCMP" => has_mask = true,
                _ => {}
            }
        }
    }
    let algorithm = match codec_card {
        Some(CardValue::String { value, .. }) => value.trim_end(),
        Some(CardValue::Invalid(value)) => value.split('/').next().unwrap_or_default().trim(),
        _ => "",
    };
    if !["RICE_1", "RICE_ONE", "GZIP_1", "GZIP_2"].contains(&algorithm) {
        return Some(format!("Unsupported tile compression {algorithm}; supported: RICE_1, GZIP_1, GZIP_2"));
    }
    if ![8, 16, 32, -32, -64].contains(&bitpix) {
        return Some(format!("Unsupported compressed BITPIX {bitpix}"));
    }
    if has_mask {
        return Some("Compressed NULL_PIXEL_MASK is not supported".into());
    }
    None
}

/// Header-only indexing never asks fitsrs to materialize an image array.
/// 只索引头与数据偏移；gzip 快速路径找到目标即停止，避免为估计大小解完整图。
pub(crate) fn metadata_from_reader<R: Read + Seek + Debug>(mut reader: R, path: &Path, options: LoadOptions, early: bool) -> Result<Metadata, String> {
    let mut summaries = Vec::new();
    let mut starts = Vec::new();
    let mut selected_compression_error = None;
    let mut end = 0;
    {
        let mut fits = Fits::from_reader(&mut reader);
        for (index, hdu) in (&mut fits).enumerate() {
            let hdu = hdu.map_err(|e| e.to_string())?;
            let mut compression_error = None;
            let (name, axes, bitpix, kind, start, size) = match &hdu {
                HDU::Primary(h) | HDU::XImage(h) => {
                    let head = h.get_header();
                    let image = head.get_xtension();
                    let bp = match image.get_bitpix() {
                        fitsrs::hdu::header::Bitpix::U8 => 8, fitsrs::hdu::header::Bitpix::I16 => 16,
                        fitsrs::hdu::header::Bitpix::I32 => 32, fitsrs::hdu::header::Bitpix::I64 => 64,
                        fitsrs::hdu::header::Bitpix::F32 => -32, fitsrs::hdu::header::Bitpix::F64 => -64,
                    };
                    (head.get_parsed::<String>("EXTNAME").unwrap_or_else(|_| if index == 0 { "PRIMARY".into() } else { format!("IMAGE {index}") }),
                     image.get_naxis().to_vec(), bp, if image.get_naxis().len() == 1 { "Spectrum" } else { "Image" }.to_string(), h.get_data_unit_byte_offset(), h.get_data_unit_byte_size())
                }
                HDU::XBinaryTable(h) => {
                    let head = h.get_header();
                    let compressed = head.get_parsed::<bool>("ZIMAGE").unwrap_or(false);
                    let axes = if compressed {
                        let n = head.get_parsed::<usize>("ZNAXIS").unwrap_or(0);
                        (1..=n.min(9)).map(|i| head.get_parsed::<u64>(&format!("ZNAXIS{i}")).unwrap_or(0)).collect()
                    } else { vec![] };
                    let bitpix = if compressed {
                        let bitpix = head.get_parsed::<i32>("ZBITPIX").unwrap_or(0);
                        compression_error = compression_rejection(head.cards(), bitpix);
                        bitpix
                    } else { -64 };
                    let fields = head.get_parsed::<usize>("TFIELDS").unwrap_or(0).min(256);
                    let names = (1..=fields).map(|i| head.get_parsed::<String>(&format!("TTYPE{i}")).unwrap_or_default()).collect::<Vec<_>>();
                    let spectrum = spectral::columns_match(&names);
                    (head.get_parsed::<String>("EXTNAME").unwrap_or_else(|_| format!("TABLE {index}")), axes,
                     bitpix,
                     if compressed { "Compressed image" } else if spectrum { "Table spectrum" } else { "Table (not a spectrum)" }.into(), h.get_data_unit_byte_offset(), h.get_data_unit_byte_size())
                }
                HDU::XASCIITable(h) => (format!("ASCII TABLE {index}"), vec![], 8, "ASCII table (unsupported)".into(), h.get_data_unit_byte_offset(), h.get_data_unit_byte_size()),
            };
            let viewable = compression_error.is_none()
                && (((axes.len() == 1 || axes.len() == 2) && axes.iter().all(|&n| n > 0)) || kind == "Table spectrum");
            if options.hdu == Some(index) {
                selected_compression_error = compression_error;
            }
            starts.push((end, start, size));
            end = padded_data_end(start, size)?;
            summaries.push(HduInfo { index, name, axes, bitpix, viewable, kind });
            if summaries.len() > 4096 { return Err("Too many HDUs".into()); }
            if early && (options.hdu == Some(index) || options.hdu.is_none() && viewable) { break; }
        }
    }
    let selected = options.hdu.or_else(|| summaries.iter().position(|h| h.viewable)).ok_or("No supported 2D image or basic spectrum HDU")?;
    let summary = summaries.get(selected).ok_or("HDU index is out of bounds")?.clone();
    if !summary.viewable {
        return Err(selected_compression_error.unwrap_or_else(|| "Selected HDU is not a supported image or basic spectrum".into()));
    }
    let (start, stop, data_size) = starts[selected];
    let header = read_header_range(&mut reader, start, stop)?;
    let info = ImageInfo { path: path.to_string_lossy().into_owned(), hdu: selected,
        width: usize::try_from(summary.axes.first().copied().unwrap_or(1)).map_err(|_|"Image dimension exceeds this platform")?, height: usize::try_from(summary.axes.get(1).copied().unwrap_or(1)).map_err(|_|"Image dimension exceeds this platform")?,
        bitpix: summary.bitpix, bscale: number(&header,"BSCALE",1.)?, bzero: number(&header,"BZERO",0.)?,
        blank: card(&header,"BLANK").or_else(|| card(&header,"ZBLANK")).and_then(|s| s.parse().ok()), hdus: summaries, header, spectrum: None };
    if !info.bscale.is_finite() || !info.bzero.is_finite() { return Err("Non-finite BSCALE/BZERO".into()); }
    Ok(Metadata { info, summary, data_start: stop, data_size })
}

pub(super) fn compressed_tile<R:Read+Seek>(reader:&mut R,info:ImageInfo,start:u64,size:u64,level:u8,x:usize,y:usize)->Result<FitsImage,String>{compressed::read_sampled(reader,info,start,size,level,x,y)}

fn read_selected<R: Read + Seek + Debug>(mut reader: R, path: &Path, options: LoadOptions) -> Result<FitsImage, String> {
    let Metadata { info, summary, data_start:stop, data_size } = metadata_from_reader(&mut reader,path,options,false)?;
    validate_image_options(&summary, options)?;
    let selected = info.hdu;
    let expected = checked_pixels(info.width, info.height)?;
    let mut image = if summary.kind == "Compressed image" {
        compressed::read(&mut reader, info, stop, data_size)?
    } else {
        reader.rewind().map_err(|e| e.to_string())?;
        let mut fits = Fits::from_reader(&mut reader);
        let hdu = fits.nth(selected).ok_or("HDU missing")?.map_err(|e| e.to_string())?;
        let pixels = match hdu {
            HDU::Primary(h) | HDU::XImage(h) => match fits.get_data(&h).pixels() {
                Pixels::U8(it) => RawPixels::U8(it.take(expected+1).collect()), Pixels::I16(it) => RawPixels::I16(it.take(expected+1).collect()),
                Pixels::I32(it) => RawPixels::I32(it.take(expected+1).collect()), Pixels::I64(it) => RawPixels::I64(it.take(expected+1).collect()),
                Pixels::F32(it) => RawPixels::F32(it.take(expected+1).collect()), Pixels::F64(it) => RawPixels::F64(it.take(expected+1).collect()),
            },
            HDU::XBinaryTable(h) => {
                if summary.kind == "Table spectrum" { return spectral::read_table(fits.get_data(&h).table_data(), info, LoadOptions { error_hdu: None, ..options }); }
                return Err("Unsupported binary table".into());
            },
            _ => return Err("Unsupported HDU".into()),
        };
        if pixels.len() != expected { return Err(format!("Truncated pixel data: expected {expected}, read {}",pixels.len())); }
        FitsImage { info, pixels, spectrum: None }
    };
    if summary.axes.len() == 1 { spectral::image_axis(&mut image)?; }
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn append_header(file: &mut Vec<u8>, cards: &[&str]) {
        assert!(file.len().is_multiple_of(2880));
        let start = file.len();
        for card in cards {
            assert!(card.len() <= 80);
            file.extend(card.as_bytes());
            file.resize(file.len() + 80 - card.len(), b' ');
        }
        file.resize(start + (file.len() - start).div_ceil(2880) * 2880, b' ');
    }

    fn primary() -> Vec<u8> {
        let mut file = Vec::new();
        append_header(&mut file, &["SIMPLE  = T", "BITPIX  = 8", "NAXIS   = 0", "EXTEND  = T", "END"]);
        file
    }

    fn add_compressed_vector(file: &mut Vec<u8>, codec: &str, name: &str, value: i16) {
        let mut raw = Vec::new();
        for _ in 0..3 {
            raw.extend(value.to_be_bytes());
        }
        let encoded = if codec == "RICE_1" {
            // Seed sample followed by the all-zero-differences code.
            vec![raw[0], raw[1], 0]
        } else {
            let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            encoder.write_all(&raw).unwrap();
            encoder.finish().unwrap()
        };
        append_header(file, &[
            "XTENSION= 'BINTABLE'", "BITPIX  = 8", "NAXIS   = 2", "NAXIS1  = 8", "NAXIS2  = 1",
            &format!("PCOUNT  = {}", encoded.len()), "GCOUNT  = 1", "TFIELDS = 1",
            "TTYPE1  = 'COMPRESSED_DATA'", "TFORM1  = '1PB'", &format!("EXTNAME = '{name}'"),
            "ZIMAGE  = T", "ZBITPIX = 16", "ZNAXIS  = 1", "ZNAXIS1 = 3", "ZTILE1  = 3",
            &format!("ZCMPTYPE= '{codec}'"), "ZNAME1  = 'BYTEPIX'", "ZVAL1   = 2",
            "CTYPE1  = 'WAVE'", "CUNIT1  = 'nm'", "CRVAL1  = 550", "CDELT1  = 2", "END",
        ]);
        file.extend((encoded.len() as i32).to_be_bytes());
        file.extend(0_i32.to_be_bytes());
        file.extend(encoded);
        file.resize(file.len().div_ceil(2880) * 2880, 0);
    }

    #[test]
    fn automatic_selection_skips_unsupported_compressed_hdu() {
        let mut file = primary();
        add_compressed_vector(&mut file, "HCOMPRESS_1", "UNSUPPORTED", 7);
        append_header(&mut file, &[
            "XTENSION= 'IMAGE   '", "BITPIX  = 8", "NAXIS   = 2",
            "NAXIS1  = 2", "NAXIS2  = 1", "PCOUNT  = 0", "GCOUNT  = 1", "END",
        ]);
        file.extend([17, 18]);
        file.resize(file.len().div_ceil(2880) * 2880, 0);

        let path = Path::new("mixed.fits");
        for early in [false, true] {
            let metadata = metadata_from_reader(Cursor::new(&file), path, LoadOptions::default(), early)
                .unwrap_or_else(|error| panic!("{error}"));
            assert_eq!(metadata.info.hdu, 2);
            assert!(!metadata.info.hdus[1].viewable);
        }
        let image = load_bytes_with_options(&file, "mixed.fits", LoadOptions::default()).unwrap();
        assert_eq!(image.info.hdu, 2);
        assert_eq!(image.physical(0), Some(17.));

        let explicit = LoadOptions { hdu: Some(1), ..Default::default() };
        let error = load_bytes_with_options(&file, "mixed.fits", explicit).err().unwrap();
        assert!(error.contains("Unsupported tile compression HCOMPRESS_1"), "{error}");
    }

    #[test]
    fn compressed_vectors_share_spectral_coordinates_and_error_hdu_pairing() {
        for codec in ["GZIP_1", "RICE_1"] {
            let mut file = primary();
            add_compressed_vector(&mut file, codec, "SCI", 7);
            add_compressed_vector(&mut file, codec, "VAR", 4);
            let image = load_bytes_with_options(
                &file, "spectrum.fits.fz", LoadOptions { error_hdu: Some(2), ..Default::default() },
            ).unwrap();
            assert_eq!(image.info.hdu, 1);
            assert_eq!(image.info.hdus[1].axes, [3]);
            assert_eq!(image.physical(1), Some(7.));

            let restored = FitsImage::from_packet(&image.to_packet().unwrap()).unwrap();
            let meta = restored.info.spectrum.unwrap();
            let data = restored.spectrum.unwrap();
            assert_eq!((meta.axis_kind.as_str(), meta.x_unit.as_str()), ("wavelength", "nm"));
            assert_eq!(meta.error_hdu, Some(2));
            assert_eq!(data.x, [550., 552., 554.]);
            assert_eq!(data.error.unwrap(), [2., 2., 2.]);
        }
    }

    #[test]
    fn image_axis_classifies_fits_coordinate_types_and_units() {
        for (ctype, cunit, kind) in [
            ("FREQ", "", "frequency"),
            ("VRAD", "", "velocity"),
            ("VOPT", "", "velocity"),
            ("VELO", "", "velocity"),
            ("ENER", "", "energy"),
            ("WAVN", "", "wavenumber"),
            ("WAVE", "", "wavelength"),
            ("AWAV", "", "wavelength"),
            ("LOGLAM", "", "wavelength"),
            ("LINEAR", "km s**-1", "velocity"),
            ("LINEAR", "cm-1", "wavenumber"),
            ("LINEAR", "MHz", "frequency"),
            ("LINEAR", "eV", "energy"),
            ("LINEAR", "Angstrom", "wavelength"),
            ("WAVE-LOG", "Angstrom", "sample"),
        ] {
            let mut bytes = Vec::new();
            append_header(&mut bytes, &[
                "SIMPLE  = T", "BITPIX  = 8", "NAXIS   = 1", "NAXIS1  = 3",
                "CRVAL1  = 10", "CDELT1  = 1", &format!("CTYPE1  = '{ctype}'"),
                &format!("CUNIT1  = '{cunit}'"), "END",
            ]);
            bytes.resize(5760, 0);
            let image = load_bytes_with_options(&bytes, "spectrum.fits", LoadOptions::default()).unwrap();
            let round_trip = FitsImage::from_packet(&image.to_packet().unwrap()).unwrap();
            assert_eq!(round_trip.info.spectrum.unwrap().axis_kind, kind, "{ctype} / {cunit}");
        }
    }

    #[test]
    fn unknown_text_axis_omits_kind_and_reads_legacy_metadata() {
        let image = load_bytes_with_options(b"x flux\n4000 3\n4001 2\n", "spectrum.txt", LoadOptions::default()).unwrap();
        let packet = image.to_packet().unwrap();
        let length = u32::from_le_bytes(packet[..4].try_into().unwrap()) as usize;
        let metadata: serde_json::Value = serde_json::from_slice(&packet[4..4 + length]).unwrap();
        assert!(metadata["spectrum"].get("axis_kind").is_none());
        let restored = FitsImage::from_packet(&packet).unwrap();
        assert!(restored.info.spectrum.unwrap().axis_kind.is_empty());
        assert_eq!(restored.spectrum.unwrap().x, [4000., 4001.]);
    }

    #[test]
    fn header_limit_stops_card_reads_before_oversized_end_marker() {
        let mut bytes = primary();
        // Remove the normal END and put one beyond the per-HDU budget.
        bytes[4 * 80..5 * 80].fill(b' ');
        let oversized = 2 * 1024 * 1024 / 2880 * 2880;
        bytes.resize(oversized, b' ');
        append_header(&mut bytes, &["END"]);
        let mut input = Cursor::new(bytes);
        let error = header_from_reader(&mut input, 0).unwrap_err();
        assert!(error.contains("exceeds 1 MiB"));
        assert_eq!(input.position(), (1024 * 1024 / 2880 * 2880) as u64);
    }

    #[test]
    fn incomplete_headers_are_rejected_before_hdu_parsing() {
        let mut missing_end = primary();
        missing_end[4 * 80..5 * 80].fill(b' ');
        assert!(header_from_reader(Cursor::new(missing_end), 0).unwrap_err().contains("before END"));

        let mut partial_extension = primary();
        partial_extension.extend(b"XTENSION");
        assert!(header_from_reader(Cursor::new(partial_extension), 1).unwrap_err().contains("before END"));
    }
}

