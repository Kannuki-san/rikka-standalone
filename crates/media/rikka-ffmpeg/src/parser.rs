use std::ptr;

use crate::avcodec::{self, AVCodecParserContext};
use crate::avutil::AV_NOPTS_VALUE;
use crate::codec_context::CodecContext;
use crate::error::{Error, Result, check};

#[derive(Debug)]
pub struct Parser(*mut AVCodecParserContext);

unsafe impl Send for Parser {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    pub data: Vec<u8>,
    pub pts: Option<i64>,
}

impl Parser {
    pub fn for_decoder(context: &CodecContext) -> Result<Self> {
        let parser = unsafe { avcodec::av_parser_init((*context.as_ptr()).codec_id) };
        match parser.is_null() {
            true => Err(Error::Unsupported("the codec has no parser".into())),
            false => Ok(Self(parser)),
        }
    }

    pub fn split(
        &mut self,
        context: &CodecContext,
        data: &[u8],
        pts: Option<i64>,
    ) -> Result<Vec<Unit>> {
        let mut padded = data.to_vec();
        padded.resize(
            data.len() + avcodec::AV_INPUT_BUFFER_PADDING_SIZE as usize,
            0,
        );
        let mut units = Vec::new();
        let mut rest = &padded[..data.len()];
        let mut stamp = pts.unwrap_or(AV_NOPTS_VALUE);
        while !rest.is_empty() {
            let used = self.step(context, rest, stamp, &mut units)?;
            stamp = AV_NOPTS_VALUE;
            rest = &rest[used..];
        }
        Ok(units)
    }

    pub fn finish(&mut self, context: &CodecContext) -> Result<Vec<Unit>> {
        let mut units = Vec::new();
        self.step(context, &[], AV_NOPTS_VALUE, &mut units)?;
        Ok(units)
    }

    fn step(
        &mut self,
        context: &CodecContext,
        data: &[u8],
        stamp: i64,
        units: &mut Vec<Unit>,
    ) -> Result<usize> {
        let (mut out, mut out_len) = (ptr::null_mut(), 0);
        let used = unsafe {
            avcodec::av_parser_parse2(
                self.0,
                context.as_ptr(),
                &mut out,
                &mut out_len,
                data.as_ptr(),
                data.len().min(i32::MAX as usize) as i32,
                stamp,
                AV_NOPTS_VALUE,
                0,
            )
        };
        let used = check("av_parser_parse2", used)? as usize;
        if !out.is_null() && out_len > 0 {
            let pts = unsafe { (*self.0).pts };
            units.push(Unit {
                data: unsafe { std::slice::from_raw_parts(out, out_len as usize) }.to_vec(),
                pts: (pts != AV_NOPTS_VALUE).then_some(pts),
            });
        } else if used == 0 && !data.is_empty() {
            return Err(Error::Unsupported("the parser made no progress".into()));
        }
        Ok(used)
    }
}

impl Drop for Parser {
    fn drop(&mut self) {
        unsafe { avcodec::av_parser_close(self.0) };
    }
}
