use super::*;
use cosmic_text::{Align,Attrs,Buffer,Color,Family,FontSystem,Metrics,Shaping,Style as Slant,SwashCache,Weight};
use slint::{SharedPixelBuffer,Rgba8Pixel};

#[derive(Default,Copy,Clone,Debug)]
pub(super) struct Point {pub pos:usize,pub x:i32,pub y:i32,pub h:i32}
struct Cell {x:i32,y:i32,w:i32,h:i32,base:usize,prefix:usize,buffer:Buffer,grid:bool,quote:bool}
struct Picture {pos:usize,y:i32,encoded:String,image:image::RgbaImage}
pub(super) struct Page{
    fonts:FontSystem,cache:SwashCache,cells:Vec<Cell>,images:Vec<Picture>,
    pub points:Vec<Point>, pub w:i32,pub h:i32,pub scroll:i32,total:i32,dark:bool
}
const LIGHT:[[u8;3];6]=[[32,40,56],[36,99,219],[189,54,75],[18,130,91],[153,86,202],[203,104,25]];
const DARK:[[u8;3];6]=[[234,238,248],[134,183,255],[255,144,157],[97,220,171],[209,170,255],[255,183,105]];
fn ink(f:&Style,dark:bool)->[u8;3]{
    if f.mark{return [32,36,42]}
    let i=if f.link.is_empty(){f.ink as usize}else{1};
    if dark{DARK[i]}else{LIGHT[i]}
}
fn attrs(f:&Style,dark:bool,idx:usize)->Attrs<'static>{
    let [r,g,b]=ink(f,dark);
    let sz=f.px() as f32;
    Attrs::new().metadata(idx).color(Color::rgb(r,g,b))
        .family(if f.kind==7||f.face==2 {Family::Monospace}else if f.face==1 {Family::Serif}else{Family::SansSerif})
        .weight(if f.flags&1!=0||matches!(f.kind,1|2){Weight::BOLD}else{Weight::NORMAL})
        .style(if f.flags&2!=0||f.kind==3{Slant::Italic}else{Slant::Normal})
        .metrics(Metrics::new(sz,sz*1.42))
}
struct Canvas{data:SharedPixelBuffer<Rgba8Pixel>,w:i32,h:i32}
impl Canvas{
    fn rect(&mut self,x:i32,y:i32,w:i32,h:i32,rgb:[u8;3]){
        let a=x.clamp(0,self.w);let b=(x+w).clamp(0,self.w);
        if a>=b{return}
        let px=Rgba8Pixel{r:rgb[0],g:rgb[1],b:rgb[2],a:255};
        for j in y.max(0)..(y+h).min(self.h){
            self.data.make_mut_slice()[(j*self.w+a)as usize..(j*self.w+b)as usize].fill(px);
        }
    }
    fn pixel(&mut self,x:i32,y:i32,c:[u8;4]){
        if x<0||y<0||x>=self.w||y>=self.h{return}
        let p=&mut self.data.make_mut_slice()[(y*self.w+x)as usize];
        let a=c[3] as u32;
        let mix=|old:u8,new:u8|((old as u32*(255-a)+new as u32*a)/255)as u8;
        p.r=mix(p.r,c[0]);p.g=mix(p.g,c[1]);p.b=mix(p.b,c[2]);
    }
}
impl Page{
    pub fn new()->Self{Self{fonts:FontSystem::new(),cache:SwashCache::new(),cells:vec![],images:vec![],points:vec![],w:0,h:0,scroll:0,total:0,dark:false}}
    pub fn hit(&self,x:i32,y:i32)->usize{
        if let Some(pic)=self.images.iter().find(|pic| y>=pic.y && y<pic.y+pic.image.height() as i32){
            return pic.pos;
        }
        self.points.iter().min_by_key(|p|(((p.y-y).max(y-p.y-p.h)).max(0), (p.x-x).abs())).map_or(0,|p|p.pos)
    }
    pub fn point(&self,pos:usize)->Point{
        self.points.iter().rev().find(|p|p.pos==pos).copied().unwrap_or_default()
    }
    fn shape(&mut self,doc:&Doc){
        self.cells.clear();self.points.clear();
        // Reuse thumbnails across keystrokes, including edits before the image.
        let mut previous=std::mem::take(&mut self.images);
        let mut y=8;let mut pos=0;let mut number=0;
        let mut offsets=vec![];let mut n=0;
        for r in &doc.runs {n+=r.n;offsets.push(n);}
        for line in doc.text.split('\n'){
            let start=offsets.partition_point(|end|*end<=pos);
            let default=Style::default();
            let f=doc.runs.get(start).map_or(&default,|r|&r.style);
            let kind=if line.is_empty(){0}else{f.kind};
            if kind==5{number+=1}else{number=0}
            let marker=match kind {4=>"• ".into(),5=>format!("{number}. "),6=>"[ ] ".into(),8=>"[x] ".into(),_=>String::new()};
            let grid=kind==10;
            let x0=10+18*f.depth as i32+if kind==3{10}else{0};
            let cols=if grid{line.matches('\t').count()+1}else{1};
            let cellw=((self.w-x0-12)/cols as i32).max(28);
            let mut height=21;
            let first=self.cells.len();
            let mut base=pos;
            for (col,text) in line.splitn(cols,'\t').enumerate(){
                let x=x0+col as i32*cellw+if grid{5}else{0};
                let mut buf=Buffer::new(&mut self.fonts,Metrics::new(15.,21.));
                buf.set_size(&mut self.fonts,Some((cellw-if grid{10}else{0}).max(8)as f32),None);
                let mut pieces=Vec::new();
                if !marker.is_empty(){pieces.push((marker.as_str(),attrs(f,self.dark,start)))}
                let mut at=base;
                while at<base+text.len(){
                    let i=offsets.partition_point(|end|*end<=at);
                    let end=offsets[i].min(base+text.len());
                    pieces.push((&doc.text[at..end],attrs(&doc.runs[i].style,self.dark,i)));
                    at=end;
                }
                let align=match f.align{1=>Align::Center,2=>Align::Right,_=>Align::Left};
                buf.set_rich_text(&mut self.fonts,pieces,&Attrs::new(),Shaping::Advanced,Some(align));
                buf.shape_until_scroll(&mut self.fonts,false);
                let origin=base as isize-marker.len() as isize;
                let mut any=false;
                for line in buf.layout_runs(){
                    let top=y+line.line_top.round()as i32;let h=line.line_height.ceil() as i32;
                    height=height.max(top-y+h);
                    for g in line.glyphs {
                        if g.start<marker.len(){continue}
                        let a=(origin+g.start as isize)as usize;let b=(origin+g.end as isize)as usize;
                        let rtl=g.level.is_rtl();
                        let lo=x+g.x.round()as i32;let hi=x+(g.x+g.w).round()as i32;
                        self.points.push(Point{pos:a,x:if rtl{hi}else{lo},y:top,h});
                        self.points.push(Point{pos:b,x:if rtl{lo}else{hi},y:top,h});
                        any=true;
                    }
                }
                if !any{self.points.push(Point{pos:base,x,y,h:21});}
                self.cells.push(Cell{x,y,w:cellw,h:0,base,prefix:marker.len(),buffer:buf,grid,quote:kind==3});
                base+=text.len()+1;
            }
            for cell in &mut self.cells[first..]{cell.h=height;}
            y+=height+if grid{9}else{5};
            for (i,run) in doc.runs.iter().enumerate().skip(start) {
                let at=offsets[i]-run.n;
                if at>=pos+line.len(){break}
                let encoded=&run.style.image;
                if encoded.is_empty(){continue}
                let image=if let Some(index)=previous.iter().position(|old|old.encoded==*encoded){
                    Some(previous.swap_remove(index).image)
                }else{super::decode_image(encoded,self.w-24,220)};
                if let Some(image)=image{
                    let h=image.height() as i32;
                    self.images.push(Picture{pos:at,y,encoded:encoded.clone(),image});
                    y+=h+6;
                }
            }
            pos+=line.len()+1;
        }
        self.total=y+8;
    }
    pub fn paint(&mut self,ui:&AppWindow,state:&Snapshot,rebuild:bool,follow:bool,focus:bool){
        let w=ui.get_paper_width().clamp(100,4096);let h=ui.get_paper_height().clamp(32,3072);
        if rebuild||self.w!=w||self.dark!=ui.get_dark(){
            if self.w!=w {self.images.clear();}
            self.w=w;self.dark=ui.get_dark();self.shape(&state.doc);
        }
        self.h=h;
        let cursor=self.point(state.caret);
        if follow {
            if cursor.y<self.scroll+3{self.scroll=cursor.y-4}
            if cursor.y+cursor.h>self.scroll+h-4{self.scroll=cursor.y+cursor.h-h+5}
        }
        self.scroll=self.scroll.clamp(0,(self.total-h).max(0));
        ui.set_paper_offset(self.scroll);ui.set_paper_extent(self.total.max(h));
        let mut c=Canvas{data:SharedPixelBuffer::new(w as u32,h as u32),w,h};
        let dark=self.dark;
        let accent=if dark{DARK[1]}else{LIGHT[1]};
        let line=if dark{[74,85,100]}else{[206,215,226]};
        let selected=if dark{[66,83,132]}else{[192,218,255]};
        c.rect(0,0,w,h,if dark{[26,32,44]}else{[255,255,255]});
        let range=state.range();
        for cell in &self.cells {
            let y=cell.y-self.scroll;
            if y+cell.h<0||y>h{continue}
            if cell.grid {
                for yy in [y-4,y+cell.h+5]{c.rect(cell.x-5,yy,cell.w,1,line)}
                for xx in [cell.x-5,cell.x+cell.w-5]{c.rect(xx,y-4,1,cell.h+9,line)}
            }
            if cell.quote{c.rect(cell.x-9,y,3,cell.h,accent)}
            for run in cell.buffer.layout_runs(){
                let top=y+run.line_top as i32;let height=run.line_height as i32;
                for g in run.glyphs {
                    let Some(r)=state.doc.runs.get(g.metadata) else{continue};
                    let f=&r.style;
                    let x=cell.x+g.x as i32;let width=g.w.ceil()as i32;
                    let pos=cell.base+g.start.saturating_sub(cell.prefix);
                    if range.contains(&pos){c.rect(x,top,width,height,selected)}
                    else if f.mark{c.rect(x,top,width,height,[255,230,154])}
                    if f.flags&4!=0||!f.link.is_empty(){c.rect(x,y+run.line_y as i32+1,width,1,ink(f,dark))}
                    if f.flags&8!=0{c.rect(x,top+height/2,width,1,ink(f,dark))}
                }
            }
            cell.buffer.draw(&mut self.fonts,&mut self.cache,Color::rgb(110,120,130),|x,dy,_,_,color|c.pixel(cell.x+x,y+dy,color.as_rgba()));
        }
        for pic in &self.images{
            let y=pic.y-self.scroll;
            if y>=h||y+pic.image.height() as i32<=0{continue}
            if range.contains(&pic.pos){c.rect(8,y-2,pic.image.width() as i32+4,pic.image.height() as i32+4,selected)}
            for (x,dy,rgb) in pic.image.enumerate_pixels(){c.pixel(10+x as i32,y+dy as i32,rgb.0)}
        }
        if focus{c.rect(cursor.x,cursor.y-self.scroll,2,cursor.h,accent)}
        ui.set_paper(slint::Image::from_rgba8(c.data));
    }
}
