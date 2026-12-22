mod legacy;
mod paint;
mod paste;
use crate::AppWindow;
use serde::{Deserialize,Serialize};
use slint::ComponentHandle;
use std::{cell::RefCell,rc::Rc,ops::Range};
use unicode_segmentation::UnicodeSegmentation;
use base64::{engine::general_purpose::STANDARD,Engine};
use clipboard_rs::{Clipboard,ClipboardContext,ClipboardContent};

#[derive(Clone,Debug,Serialize,Deserialize,PartialEq,Default)]
#[serde(default)]
struct Style {
    flags:u8, size:u8, face:u8, ink:u8, mark:bool, link:String,
    kind:u8, align:u8, depth:u8, image:String,
}
const COLORS: [&str;6]=["","#2463db","#bd364b","#12825b","#9956ca","#cb6819"];
impl Style {
    fn px(&self)->u8 { if self.size!=0 {self.size.clamp(10,48)} else {match self.kind {1=>26,2=>20,7=>14,_=>15}} }
    fn format(&mut self, op:&str, val:&str, on:bool) {
        match op {
            "bold"|"italic"|"under"|"strike"=>{
                let bit=match op {"bold"=>1,"italic"=>2,"under"=>4,_=>8};
                self.flags=(self.flags & !bit) | if on {bit} else {0};
            }
            "font"=>self.face=val.parse::<u8>().unwrap_or(0).min(2),
            "size"=>self.size=val.parse::<u8>().unwrap_or(15).clamp(10,48),
            "ink"=>self.ink=val.parse::<u8>().unwrap_or(0).min(5),
            "mark"=>self.mark=on,
            "link"=>self.link=safe_link(val),
            "align"=>self.align=val.parse::<u8>().unwrap_or(0).min(2),
            "indent"=>self.depth=(self.depth+1).min(6),
            "outdent"=>self.depth=self.depth.saturating_sub(1),
            "kind"=>{self.kind=val.parse().unwrap_or(0);self.size=0;}
            "reset"=>{let image=std::mem::take(&mut self.image);*self=Style{image,..Default::default()};}
            _=>{}
        }
    }
}
fn safe_link(s:&str)->String {
    let v=s.trim();
    if v.len()<=2048 && !v.chars().any(char::is_control) &&
        reqwest::Url::parse(v).is_ok_and(|u|matches!(u.scheme(),"https"|"http"|"mailto")) {v.into()} else {String::new()}
}
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq)]
pub struct Run { n:usize, style:Style }
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq)]
#[serde(untagged)]
pub enum Layout { Classic(legacy::Layout), Native{runs:Vec<Run>} }
impl Default for Layout {fn default()->Self {Self::Classic(vec![])}}
#[derive(Clone,Default)]
struct Doc {text:String,runs:Vec<Run>}
impl Doc {
    fn from(text:&str,layout:&Layout)->Self{
        let mut d=Self::default();
        match layout{
            Layout::Classic(v)=>if let Some(rows)=legacy::decode(text,v){
                for (i,b) in rows.iter().enumerate(){
                    if i>0 {d.push("\n",&Style::default());}
                    d.push(&b.value,&Style{kind:b.kind as u8,flags:b.bold as u8+2*b.italic as u8,..Default::default()});
                }
                return d
            },
            Layout::Native{runs}=>{
                let mut n=0usize;
                if runs.iter().all(|r|{
                    n=n.saturating_add(r.n);
                    r.n>0 && text.is_char_boundary(n) && r.style.ink<6 && r.style.kind<=10 &&
                    r.style.depth<=6 && r.style.align<=2 && r.style.face<=2 &&
                    (r.style.image.is_empty() || (r.style.image.len()<=2_000_000 && r.style.image.bytes().all(|b| b.is_ascii_alphanumeric()||b"+/=".contains(&b))))
                }) && n==text.len(){return Self{text:text.into(),runs:runs.clone()}}
            }
        }
        d.push(text,&Style::default()); d
    }
    fn push(&mut self,s:&str,f:&Style) {
        if s.is_empty(){return}
        self.text.push_str(s);
        if let Some(last)=self.runs.last_mut().filter(|r| r.style==*f && f.image.is_empty()){last.n+=s.len()}
        else {self.runs.push(Run{n:s.len(),style:f.clone()})}
    }
    fn spans(&self,range:Range<usize>)->impl Iterator<Item=(&str,&Style)> {
        let mut pos=0;
        self.runs.iter().scan((),move |_,r|{
            let start=pos;pos+=r.n;
            if start>=range.end {return None}
            let a=start.max(range.start);let b=pos.min(range.end);
            Some((a<b).then(||(&self.text[a..b],&r.style)))
        }).flatten()
    }
    fn style(&self,p:usize)->Style {
        let p=p.min(self.text.len().saturating_sub(1));
        let mut n=0;
        self.runs.iter().find(|r|{n+=r.n;p<n}).map(|r|r.style.clone()).unwrap_or_default()
    }
    fn slice(&self,range:Range<usize>)->Self {
        let mut d=Self::default();for (s,f) in self.spans(range){d.push(s,f)}d
    }
    fn append(&mut self,d:&Self){for (s,f) in d.spans(0..d.text.len()){self.push(s,f)}}
    fn replace(&mut self,r:Range<usize>,with:&Self){
        let mut out=self.slice(0..r.start);out.append(with);
        for (s,f) in self.spans(r.end..self.text.len()){out.push(s,f)}
        *self=out;
    }
    fn line(&self,p:usize)->Range<usize>{
        self.text[..p].rfind('\n').map_or(0,|x|x+1)..self.text[p..].find('\n').map_or(self.text.len(),|i|p+i)
    }
    fn html(&self)->String{
        let mut html=String::new();let mut offset=0;let mut list="";let mut table=false;
        for line in self.text.split('\n') {
            let style=self.style(offset);
            let block=if line.is_empty(){0}else{style.kind};
            let next=match block{4=>"ul",5=>"ol",_=>""};
            if list!=next{
                if !list.is_empty(){html+=&format!("</{list}>");}
                list=next;
            }
            if table && block!=10{html+="</table>";table=false;}
            if block==10&&!table{html+="<table style=\"border-collapse:collapse\" border=\"1\">";table=true;}
            let tag=match block{1=>"h1",2=>"h2",3=>"blockquote",4|5=>"li",7=>"pre",10=>"tr",_=>"p"};
            if !next.is_empty()&&!html.ends_with("</li>"){html+=&format!("<{next}>");}
            let align=["left","center","right"][style.align as usize];
            html+=&format!("<{tag} style=\"text-align:{align};margin:4px 0 4px {}px\">",style.depth*18);
            if block==6 {html+="☐ "}else if block==8{html+="☑ "}
            let mut start=offset;
            for cell in line.splitn(if block==10{usize::MAX}else{1},'\t'){
            if block==10{html+="<td>"}
            if cell.is_empty(){html+="<br>"}
            for (s,f) in self.spans(start..start+cell.len()){
                if !f.image.is_empty(){html+=&format!("<img alt=\"Image\" style=\"max-width:100%\" src=\"data:image/png;base64,{}\">",f.image);continue}
                let mut css=format!("font-size:{}px;font-family:{};",f.px(),if f.kind==7 {"monospace"} else {["sans-serif","serif","monospace"][f.face as usize]});
                if f.ink!=0{css+=&format!("color:{};",COLORS[f.ink as usize]);}
                if f.mark {css+="background-color:#ffe69a;color:#20242a;"}
                for (i,t) in ["strong","em","u","s"].iter().enumerate(){if f.flags&(1<<i)!=0{html+=&format!("<{t}>")}}
                let url=safe_link(&f.link);
                if !url.is_empty(){html+=&format!("<a href=\"{}\">",escape(&url))}
                html+=&format!("<span style=\"{css}\">{}</span>",escape(s));
                if !url.is_empty(){html+="</a>"}
                for (i,t) in ["strong","em","u","s"].iter().enumerate().rev(){if f.flags&(1<<i)!=0{html+=&format!("</{t}>")}}
            }
            if block==10{html+="</td>"}
            start+=cell.len()+1;
            }
            html+=&format!("</{tag}>"); offset+=line.len()+1;
        }
        if table{html+="</table>"}
        if !list.is_empty(){html+=&format!("</{list}>")}
        html
    }
}
fn escape(v:&str)->String{v.replace('&',"&amp;").replace('<',"&lt;").replace('>',"&gt;").replace('"',"&quot;")}
pub fn render(body:&str,layout:&Layout)->Option<String>{
    if let Layout::Classic(v)=layout{return legacy::render(body,v)}
    let d=Doc::from(body,layout);
    d.runs.iter().any(|r|r.style!=Style::default()).then(||d.html())
}
#[derive(Clone,Default)]
struct Snapshot {doc:Rc<Doc>,anchor:usize,caret:usize,typing:Style}
impl Snapshot{
    fn range(&self)->Range<usize>{self.anchor.min(self.caret)..self.anchor.max(self.caret)}
    fn jump(&mut self,position:usize,extend:bool){
        if !self.doc.text.is_char_boundary(position){return}
        self.caret=position;
        if !extend{self.anchor=position}
        let at=if self.range().is_empty()&&!self.doc.text[..position].ends_with('\n'){position.saturating_sub(1)}else{self.range().start};
        self.typing=self.doc.style(at);
        if self.typing.kind==9||!self.typing.image.is_empty(){self.typing=Style::default();}
    }
    fn replace(&mut self,d:&Doc){
        let range=self.range();let next=range.start+d.text.len();
        Rc::make_mut(&mut self.doc).replace(range,d);
        self.jump(next,false);
    }
    fn insert(&mut self,s:&str){
        let style=self.typing.clone();
        let mut d=Doc::default();d.push(s,&style);self.replace(&d);
        self.typing=style;
        if s=="\n"&&matches!(self.typing.kind,1|2|3|8){self.typing=Style::default()}
    }
    fn format(&mut self,op:&str,val:&str){
        let mut r=self.range();
        let para=matches!(op,"kind"|"align"|"indent"|"outdent");
        if para{
            r.start=self.doc.line(r.start).start;
            r.end=self.doc.line(if r.end>r.start && self.doc.text[..r.end].ends_with('\n'){r.end-1}else{r.end}).end;
        }
        let bit=match op{"bold"=>1,"italic"=>2,"under"=>4,"strike"=>8,_=>0};
        let on=if op=="mark"{!self.typing.mark}else{self.typing.flags&bit==0};
        self.typing.format(op,val,on);
        if r.is_empty(){
            if op=="link"&&!self.typing.link.is_empty(){let link=self.typing.link.clone();self.insert(&link);self.typing.link.clear()}
            return
        }
        let mut d=Doc::default();
        for (t,f) in self.doc.spans(r.clone()){
            let mut style=f.clone();
            if style.image.is_empty(){style.format(op,val,on)}
            d.push(t,&style);
        }
        Rc::make_mut(&mut self.doc).replace(r,&d);
    }
    fn prev(&self)->usize{self.doc.text[..self.caret].grapheme_indices(true).next_back().map_or(0,|(i,_)|i)}
    fn next(&self)->usize{self.caret+self.doc.text[self.caret..].graphemes(true).next().map_or(0,str::len)}
}
fn decode_image(encoded:&str,w:i32,h:i32)->Option<image::RgbaImage>{
    let bytes=STANDARD.decode(encoded).ok()?;
    let img=limited_image(&bytes)?;
    Some(img.thumbnail(w.max(1)as u32,h.max(1)as u32).to_rgba8())
}
fn limited_image(bytes:&[u8])->Option<image::DynamicImage>{
    let mut reader=image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits=image::Limits::default();limits.max_image_width=Some(8192);limits.max_image_height=Some(8192);limits.max_alloc=Some(64*1024*1024);
    reader.limits(limits);reader.decode().ok()
}
fn picture()->Result<Option<String>,()>{
    let Some(path)=rfd::FileDialog::new().add_filter("Image",&["png","jpg","jpeg","webp","gif"]).pick_file()else{return Ok(None)};
    if path.metadata().map_err(|_|())?.len()>12_000_000{return Err(())}
    let img=limited_image(&std::fs::read(path).map_err(|_|())?).ok_or(())?;
    for limit in [1280,900,640]{
        let mut out=std::io::Cursor::new(Vec::new());
        img.thumbnail(limit,limit).write_to(&mut out,image::ImageFormat::Png).map_err(|_|())?;
        if out.get_ref().len()<=1_300_000{return Ok(Some(STANDARD.encode(out.into_inner())))}
    }
    Err(())
}
#[derive(Default)]
struct Editor{
    state:Snapshot,undo:Vec<Snapshot>,redo:Vec<Snapshot>,
    page:Option<paint::Page>,focus:bool,clipboard:Option<ClipboardContext>,
    copied:Option<Doc>,last:Option<std::time::Instant>
}
impl Editor {
    fn sync(&mut self,ui:&AppWindow,changed:bool,follow:bool){
        let s=&self.state.typing;
        ui.set_pen_flags(s.flags as i32);
        ui.set_pen_size(s.px() as i32);
        ui.set_pen_font(s.face as i32);
        ui.set_pen_ink(s.ink as i32);
        ui.set_pen_mark(s.mark);
        ui.set_pen_kind(s.kind as i32);
        ui.set_pen_align(s.align as i32);
        ui.set_pen_link(s.link.as_str().into());
        ui.set_can_undo(!self.undo.is_empty());ui.set_can_redo(!self.redo.is_empty());
        if ui.get_paper_width()>1 && ui.get_paper_height()>1{
            self.page.get_or_insert_with(paint::Page::new).paint(ui,&self.state,changed,follow,self.focus)
        }
    }
    fn reset(&mut self,d:Doc){
        self.undo.clear();self.redo.clear();self.last=None;
        self.state=Snapshot{doc:Rc::new(d),..Default::default()};
        self.state.jump(0,false);
        if let Some(page)=&mut self.page{page.scroll=0}
    }
    fn remember(&mut self,typing:bool){
        if !typing||!self.last.is_some_and(|t|t.elapsed().as_millis()<650){
            self.undo.push(self.state.clone());
            let mut size=0usize;
            let keep=self.undo.iter().rev().take(80).take_while(|s|{
                size+=s.doc.text.len()+s.doc.runs.iter().map(|r|r.style.image.len()+r.style.link.len()+96).sum::<usize>();
                size<=32_000_000
            }).count().max(1);
            self.undo.drain(..self.undo.len()-keep);
        }
        self.redo.clear();self.last=typing.then(std::time::Instant::now)
    }
    fn copy(&mut self)->bool{
        if self.state.range().is_empty(){return false}
        let d=self.state.doc.slice(self.state.range());
        if self.clipboard.is_none(){self.clipboard=ClipboardContext::new().ok()}
        let Some(c)=&self.clipboard else{return false};
        if c.set(vec![ClipboardContent::Text(d.text.clone()),ClipboardContent::Html(d.html())]).is_err(){return false}
        self.copied=Some(d);true
    }
    fn paste(&mut self,plain:bool)->Option<Doc>{
        if self.clipboard.is_none(){self.clipboard=ClipboardContext::new().ok()}
        let c=self.clipboard.as_ref()?;
        let text=c.get_text().ok().unwrap_or_default().replace("\r\n","\n").replace('\r',"\n");
        if !plain{
            if let Ok(html)=c.get_html(){
                if html.len()<=4_000_000{
                    if let Some(d)=&self.copied{if text==d.text && html.contains(&d.html()){return Some(d.clone())}}
                    if let Some(d)=paste::parse(&html){return Some(d)}
                }
            }
        }
        if text.is_empty()||text.len()>2_000_000{return None}
        let mut d=Doc::default();d.push(&text,&self.state.typing);Some(d)
    }
    fn event(&mut self,ui:&AppWindow,mut op:&str,arg:&str,x:i32,y:i32,shift:bool,ctrl:bool)->bool{
        if op=="key"{
            if ctrl{
                op=match arg.to_ascii_lowercase().as_str(){
                    "a"=>"all","b"=>"bold","i"=>"italic","u"=>"under","c"=>"copy","v"=>"paste","x"=>"cut",
                    "z" if shift=>"redo","z"=>"undo","y"=>"redo",_=>return false
                }
            }else if !arg.is_empty() && !arg.chars().any(|c|c.is_control()||('\u{e000}'..='\u{f8ff}').contains(&c)){op="text"}
            else{return false}
        }
        if op!="text"{self.last=None}
        let mut changed=false;
        let mut follow=true;
        match op{
            "resize"=>{follow=false}
            "focus"=>self.focus=true,
            "blur"=>{self.focus=false;follow=false}
            "wheel"|"scroll"=>{
                if let Some(p)=&mut self.page{p.scroll=if op=="wheel"{p.scroll-y}else{y}}
                follow=false;
            }
            "down"|"drag"|"word"=>{
                let Some(p)=&self.page else{return false};
                let at=p.hit(x,y+p.scroll);
                self.state.jump(at,shift||op=="drag");
                if op=="word"{
                    if let Some((a,t))=self.state.doc.text.split_word_bound_indices().find(|(i,s)|at>=*i&&at<*i+s.len()){
                        self.state.anchor=a;self.state.caret=a+t.len();
                    }
                }
            }
            "all"=>{self.state.anchor=0;self.state.jump(self.state.doc.text.len(),true)}
            "left"|"right"|"up"|"downkey"|"home"|"end"=>{
                let s=&mut self.state;
                let dest=match op{
                    "left" if !shift&&!s.range().is_empty()=>s.range().start,
                    "right" if !shift&&!s.range().is_empty()=>s.range().end,
                    "left"=>s.prev(),"right"=>s.next(),
                    "home"=>if ctrl{0}else{s.doc.line(s.caret).start},
                    "end"=>if ctrl{s.doc.text.len()}else{s.doc.line(s.caret).end},
                    _=>{let Some(p)=&self.page else{return false};let pt=p.point(s.caret);p.hit(pt.x,pt.y+if op=="up"{-8}else{pt.h+8})}
                };
                s.jump(dest,shift)
            }
            "copy"=>{self.copy();}
            "undo"|"redo"=>{
                let (from,to)=if op=="undo"{(&mut self.undo,&mut self.redo)}else{(&mut self.redo,&mut self.undo)};
                if let Some(old)=from.pop(){to.push(std::mem::replace(&mut self.state,old));changed=true}
            }
            "cut"|"delete"|"back"=>{
                if op=="cut"&&!self.copy(){return false}
                self.remember(false);
                let s=&mut self.state;
                if s.range().is_empty(){s.anchor=if op=="back"{s.prev()}else{s.next()}}
                s.replace(&Doc::default());changed=true;
            }
            "paste"=>if let Some(d)=self.paste(shift){self.remember(false);self.state.replace(&d);changed=true},
            "image"=>match picture(){
                Ok(Some(data))=>{
                    if self.state.doc.runs.iter().map(|r|r.style.image.len()).sum::<usize>()+data.len()>8_000_000{
                        ui.set_status("Image limit / Límite de imágenes".into());return false
                    }
                    self.remember(false);
                    let mut d=Doc::default();d.push("\n",&Style::default());
                    d.push("▧",&Style{kind:9,image:data,..Default::default()});d.push("\n",&Style::default());
                    self.state.replace(&d);changed=true;
                }
                Ok(None)=>return false,
                Err(())=>{ui.set_status("Invalid image / Imagen no compatible".into());return false}
            },
            "text"|"enter"|"tab"|"signature"=>{
                self.remember(op=="text"&&self.state.range().is_empty());
                let s=&mut self.state;
                if op=="tab" && s.typing.kind==10 {
                    if shift{let prev=s.doc.text[..s.caret].trim_end_matches('\t').rfind(['\t','\n']).map_or(0,|p|p+1);s.jump(prev,false)}
                    else if let Some(p)=s.doc.text[s.caret..].find(['\t','\n']){s.jump(s.caret+p+1,false)}
                    else{s.insert("\t")}
                }else if op=="enter"&&s.typing.kind==10{s.insert("\n\t\t");s.jump(s.caret-2,false)}
                else{s.insert(match op{"enter"=>"\n","tab"=>"\t",_=>arg})}
                changed=true;
            }
            "table"=>{
                self.remember(false);
                let mut d=Doc::default();d.push("\n",&Style::default());d.push("\t\t\n\t\t",&Style{kind:10,..Default::default()});d.push("\n",&Style::default());
                let pos=self.state.range().start+1;
                self.state.replace(&d);self.state.jump(pos,false);self.state.typing.kind=10;changed=true
            }
            _=>{
                if op=="link"&&!arg.trim().is_empty()&&safe_link(arg).is_empty(){
                    ui.set_status("URL: https://, http://, mailto:".into());return false
                }
                self.remember(false);self.state.format(op,arg);changed=true;
            }
        }
        self.sync(ui,changed,follow);changed
    }
}
pub fn attach(ui:&AppWindow){
    let state=Rc::new(RefCell::new(Editor::default()));
    let weak=ui.as_weak();
    let writer=state.clone();
    ui.on_editor_load(move|text,layout|{
        let Some(ui)=weak.upgrade() else{return};
        let mut e=writer.borrow_mut();
        let layout=serde_json::from_str(layout.as_str()).unwrap_or_default();
        e.reset(Doc::from(&text,&layout));e.sync(&ui,true,true);
    });
    let reader=state.clone();
    ui.on_editor_read(move||{
        let e=reader.borrow();
        let d=&e.state.doc;
        serde_json::to_string(&(&d.text,Layout::Native{runs:d.runs.clone()})).unwrap().into()
    });
    let weak=ui.as_weak();
    ui.on_editor_action(move|op,arg,x,y,shift,ctrl|{
        let Some(ui)=weak.upgrade() else{return false};
        let Ok(mut e)=state.try_borrow_mut() else{return false};
        e.event(&ui,&op,&arg,x,y,shift,ctrl)
    });
}
pub fn load(ui:&AppWindow,body:&str,layout:&Layout){ui.invoke_editor_load(body.into(),serde_json::to_string(layout).unwrap().into())}
pub fn read(ui:&AppWindow)->(String,Layout){serde_json::from_str(ui.invoke_editor_read().as_str()).expect("editor snapshot")}

#[test]
fn unicode_selection_and_legacy(){
    let mut s=Snapshot::default();
    s.insert("A👩‍💻é<&");
    s.jump(1,false);
    s.jump(s.next(),true);
    s.format("bold","");
    assert_eq!(s.doc.slice(s.range()).text,"👩‍💻");
    assert!(s.doc.html().contains("👩‍💻</span></strong>"));
    assert!(s.doc.html().contains("&lt;&amp;"));
    s.insert("ñ");
    assert_eq!(s.doc.text,"Añé<&");
    let old:Layout=serde_json::from_str("[[2,1,true,false]]").unwrap();
    assert_eq!(Doc::from("á",&old).style(0).kind,1);
    assert_eq!(Doc::from("abx",&old).style(0),Style::default());
}
#[test]
fn table_html(){
    let mut d=Doc::default();d.push("Uno\tDos\nA\tB",&Style{kind:10,flags:1,..Default::default()});
    assert_eq!(d.html().matches("<td><strong>").count(),4);
    assert_eq!(d.html().matches("</strong></td>").count(),4);
}
