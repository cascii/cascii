use super::LoopControl;
use crate::FfmpegConfig;
use anyhow::{bail,ensure,Context,Result};
use image::RgbImage;
use std::{fs,path::{Path,PathBuf},process::{Command,Stdio}};

fn run(command:&mut Command,log:&Path,control:&LoopControl<'_>) -> Result<()> {
    control.check()?;
    let error_file=fs::File::create(log)?;
    #[cfg(windows)]
    {use std::os::windows::process::CommandExt;command.creation_flags(0x08000000);}
    let mut child=command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::from(error_file)).spawn().context("Unable to start FFmpeg motion interpolation")?;
    loop {
        if (control.cancelled)() {let _=child.kill();let _=child.wait();bail!("Loop interpolation cancelled");}
        match child.try_wait() {
            Ok(Some(status)) if status.success()=>return Ok(()),
            Ok(Some(_))=>{let message=fs::read_to_string(log).unwrap_or_default();bail!("FFmpeg motion interpolation failed: {}",message.chars().take(2500).collect::<String>());},
            Ok(None)=>std::thread::sleep(std::time::Duration::from_millis(20)),
            Err(error)=>{let _=child.kill();let _=child.wait();return Err(error.into());},
        }
    }
}

/// Interpolate the middle pair of six chronological context images.
///
/// Samples 2 and 3 are the seam endpoints, with two neighbours on each side.
/// The returned directory contains exactly `frames` numbered PNGs, excluding
/// both endpoints. The caller owns `work` and its cleanup. No GUI/runtime needed.
pub fn interpolate_motion_bridge(context:&[RgbImage;6],frames:usize,work:&Path,config:&FfmpegConfig,control:&LoopControl<'_>) -> Result<PathBuf> {
    control.check()?;
    ensure!(frames<=120,"At most 120 frames per bridge are supported");
    fs::create_dir_all(work)?;
    let job = tempfile::tempdir_in(work)?;
    let input=job.path().join("input");let output=job.path().join("bridges");
    fs::create_dir_all(&input)?;fs::create_dir_all(&output)?;
    if frames==0 {return Ok(job.keep().join("bridges"));}
    let dimensions=context[0].dimensions();
    ensure!(dimensions.0>=32 && dimensions.1>=32 && dimensions.0<=4096 && dimensions.1<=4096 && context.iter().all(|image|image.dimensions()==dimensions),"Motion context images must have matching dimensions between 32 and 4096 pixels");
    for (position,image) in context.iter().enumerate() {
        control.check()?;image.save(input.join(format!("frame_{position:06}.png")))?;
    }
    (control.progress)(15.0,"Estimating motion across the transition");
    let multiplier=frames+1;
    let filter=format!("minterpolate=fps={multiplier}:mi_mode=mci:mc_mode=aobmc:me_mode=bidir:mb_size=8:vsbmc=1:search_param=64:scd=none,select=between(n\\,{}\\,{})",2*multiplier+1,3*multiplier-1);
    let mut command=Command::new(config.ffmpeg_path.as_deref().unwrap_or_else(||Path::new("ffmpeg")));
    command.args(["-hide_banner","-loglevel","error","-nostdin","-y","-framerate","1","-i"]).arg(input.join("frame_%06d.png")).args(["-vf",&filter,"-fps_mode","passthrough","-frames:v",&frames.to_string(),"-start_number","0"]).arg(output.join("frame_%06d.png"));
    run(&mut command,&job.path().join("ffmpeg.log"),control)?;
    for index in 0..frames {ensure!(output.join(format!("frame_{index:06}.png")).is_file(),"FFmpeg did not generate the requested number of bridge frames");}
    fs::remove_dir_all(input)?;
    Ok(job.keep().join("bridges"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_motion_bridge_and_cancellation_need_no_async_runtime() {
        if Command::new("ffmpeg").arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_err() {eprintln!("FFmpeg not installed; native interpolation is covered by host integration tests");return;}
        let images=[12u32,16,20,36,40,44].map(|x| {
            let mut image=RgbImage::new(128,96);
            for y in 32..64 {for column in x..x+24 {let value=130+((column-x)*17+(y-32)*29)%126;image.put_pixel(column,y,image::Rgb([value as u8;3]));}}
            image
        });
        let root=tempfile::tempdir().unwrap();
        let output=interpolate_motion_bridge(&images,3,root.path(),&FfmpegConfig::default(),&LoopControl {cancelled:&||false,progress:&|_,_|{}}).unwrap();
        let mut positions=Vec::new();
        for index in 0..3 {
            let image=image::open(output.join(format!("frame_{index:06}.png"))).unwrap().to_rgb8();
            let weight=image.pixels().map(|pixel|f64::from(pixel[0])).sum::<f64>();
            let moment=image.enumerate_pixels().map(|(x,_,pixel)|f64::from(x)*f64::from(pixel[0])).sum::<f64>();
            positions.push(moment/weight);
        }
        assert!(positions.windows(2).all(|pair|pair[1]>pair[0]));
        assert!(interpolate_motion_bridge(&images,3,&root.path().join("cancelled"),&FfmpegConfig::default(),&LoopControl {cancelled:&||true,progress:&|_,_|{}}).is_err());
        assert!(!root.path().join("cancelled").exists());
    }
}
