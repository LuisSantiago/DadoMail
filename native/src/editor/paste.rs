use super::*;
use scraper::{Html,Node,ElementRef};

// Import only supported formatting. Never load resources from the clipboard.
pub(super) fn parse(html:&str)->Option<Doc>{
    let doc=Html::parse_fragment(html);
    let mut out=Doc::default();
    let mut last=None;
    let mut cost=0usize;
    for node in doc.tree.root().descendants(){
        let text=match node.value(){
            Node::Text(s)=>s.as_ref(),
            Node::Element(e) if e.name()=="br"=>"\n",
            _=>continue
        };
        let path=node.ancestors().filter_map(ElementRef::wrap).take(65).collect::<Vec<_>>();
        if path.len()>64||path.iter().any(|e|matches!(e.value().name(),"script"|"style"|"svg"|"head"|"template"|"iframe"|"noscript")){continue}
        let mut f=Style::default();
        let mut block=None;
        let mut numbered=false;
        for el in path.iter().rev(){
            let e=el.value();
            if matches!(e.name(),"p"|"div"|"li"|"pre"|"blockquote"|"h1"|"h2"|"tr"){block=Some(el.id())}
            match e.name(){
                "b"|"strong"=>f.flags|=1,"em"|"i"=>f.flags|=2,"u"=>f.flags|=4,"del"|"s"|"strike"=>f.flags|=8,
                "mark"=>f.mark=true,"h1"=>f.kind=1,"h2"=>f.kind=2,"blockquote"=>f.kind=3,
                "ol"=>numbered=true,"ul"=>numbered=false,"li"=>f.kind=if numbered{5}else{4},
                "pre"=>f.kind=7,"code"=>f.face=2,
                "a"=>f.link=safe_link(e.attr("href").unwrap_or("")),
                _=>{}
            }
            let css=e.attr("style").unwrap_or("");
            cost+=css.len()+f.link.len()+64;
            if cost>16_000_000{return None}
            for rule in css.split(';'){
                let Some((key,value))=rule.split_once(':') else{continue};
                let value=value.trim().to_ascii_lowercase();
                let v=value.as_str();
                match key.trim(){
                    "font-weight" if v=="bold"||v.parse::<u16>().unwrap_or(0)>=600=>f.flags|=1,
                    "font-style" if v=="italic"=>f.flags|=2,
                    "text-decoration"|"text-decoration-line"=>{
                        if v.contains("underline"){f.flags|=4}
                        if v.contains("line-through"){f.flags|=8}
                    }
                    "text-align"=>f.align=match v{"center"=>1,"right"=>2,_=>0},
                    "font-family"=>f.face=if v.contains("mono"){2}else if v=="serif"||v.contains("times"){1}else{0},
                    "font-size" if v.ends_with("px")=>f.size=v.trim_end_matches("px").parse::<u8>().unwrap_or(15).clamp(10,48),
                    "color"=>f.ink=COLORS.iter().position(|c|*c==v).unwrap_or(0)as u8,
                    "background-color" if v!=""&&v!="transparent"=>f.mark=true,
                    _=>{}
                }
            }
        }
        if text!="\n"&&text.trim().is_empty()&&text.contains('\n')&&f.kind!=7{continue}
        if block!=last&&!out.text.is_empty()&&!out.text.ends_with('\n'){out.push("\n",&Style::default())}
        last=block;
        out.push(text,&f);
    }
    (!out.text.trim().is_empty()).then_some(out)
}

#[test]
fn import_clipboard(){
    let d=parse("<p>Hola <b>José</b></p><p><a href='javascript:x'>Z</a><script>hidden</script></p>").unwrap();
    assert_eq!(d.text,"Hola José\nZ");
    assert_eq!(d.style(5).flags,1);
    assert!(!d.html().contains("javascript"));
}
