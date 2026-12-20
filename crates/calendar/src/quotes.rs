//! A quote for each day (danh ngôn), as on a tear-off calendar: Vietnamese proverbs and
//! sayings of old thinkers, in Vietnamese. The same day always gives the same quote; days
//! next to each other give quotes far apart in the list.
//!
//! `quotes.txt` next to the calendar's data (one quote a line, `text — author`, `#` for a
//! comment) takes the place of the built-in list when it has any.

use std::fs;
use std::path::Path;
use chrono::{Datelike, NaiveDate};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    pub text: String,
    /// Empty when unknown.
    pub author: String,
}

/// Proverbs (tục ngữ, ca dao) and sayings of authors dead long ago, translated.
const BUILT_IN: &[(&str, &str)] = &[
    ("Có công mài sắt, có ngày nên kim.", "Tục ngữ"),
    ("Uống nước nhớ nguồn.", "Tục ngữ"),
    ("Học thầy không tày học bạn.", "Tục ngữ"),
    ("Đi một ngày đàng, học một sàng khôn.", "Tục ngữ"),
    ("Một cây làm chẳng nên non, ba cây chụm lại nên hòn núi cao.", "Ca dao"),
    ("Ăn quả nhớ kẻ trồng cây.", "Tục ngữ"),
    ("Thất bại là mẹ thành công.", "Tục ngữ"),
    ("Tốt gỗ hơn tốt nước sơn.", "Tục ngữ"),
    ("Lời nói chẳng mất tiền mua, lựa lời mà nói cho vừa lòng nhau.", "Ca dao"),
    ("Nước chảy đá mòn.", "Tục ngữ"),
    ("Không thầy đố mày làm nên.", "Tục ngữ"),
    ("Kiến tha lâu cũng đầy tổ.", "Tục ngữ"),
    ("Ai ơi chớ bỏ ruộng hoang, bao nhiêu tấc đất tấc vàng bấy nhiêu.", "Ca dao"),
    ("Muốn sang thì bắc cầu kiều, muốn con hay chữ thì yêu lấy thầy.", "Ca dao"),
    ("Gần mực thì đen, gần đèn thì sáng.", "Tục ngữ"),
    ("Ăn có nhai, nói có nghĩ.", "Tục ngữ"),
    ("Người sống đống vàng.", "Tục ngữ"),
    ("Chớ thấy sóng cả mà ngã tay chèo.", "Tục ngữ"),
    ("Có chí thì nên.", "Tục ngữ"),
    ("Một điều nhịn, chín điều lành.", "Tục ngữ"),
    ("Lá lành đùm lá rách.", "Tục ngữ"),
    ("Đói cho sạch, rách cho thơm.", "Tục ngữ"),
    ("Học ăn, học nói, học gói, học mở.", "Tục ngữ"),
    ("Bầu ơi thương lấy bí cùng, tuy rằng khác giống nhưng chung một giàn.", "Ca dao"),
    ("Ai ơi bưng bát cơm đầy, dẻo thơm một hạt đắng cay muôn phần.", "Ca dao"),
    ("Công cha như núi Thái Sơn, nghĩa mẹ như nước trong nguồn chảy ra.", "Ca dao"),
    ("Mưa dầm thấm lâu.", "Tục ngữ"),
    ("Tre già măng mọc.", "Tục ngữ"),
    ("Nhất tự vi sư, bán tự vi sư.", "Tục ngữ"),
    ("Cái khó ló cái khôn.", "Tục ngữ"),
    ("Việc hôm nay chớ để ngày mai.", "Tục ngữ"),
    ("Thua keo này, bày keo khác.", "Tục ngữ"),
    ("Biết thì thưa thốt, không biết thì dựa cột mà nghe.", "Tục ngữ"),
    ("Một con ngựa đau, cả tàu bỏ cỏ.", "Tục ngữ"),
    ("Ở hiền gặp lành.", "Tục ngữ"),
    ("Chim có tổ, người có tông.", "Tục ngữ"),
    ("Dù xây chín bậc phù đồ, không bằng làm phước cứu cho một người.", "Ca dao"),
    ("Đường đi khó không khó vì ngăn sông cách núi, mà khó vì lòng người ngại núi e sông.", "Nguyễn Bá Học"),
    ("Việc nhân nghĩa cốt ở yên dân.", "Nguyễn Trãi"),
    ("Lấy đại nghĩa để thắng hung tàn, lấy chí nhân để thay cường bạo.", "Nguyễn Trãi"),
    ("Hiền tài là nguyên khí của quốc gia.", "Thân Nhân Trung"),
    ("Nếu giặc đánh như vũ bão thì không đáng sợ, đáng sợ là giặc gặm nhấm như tằm ăn dâu.", "Trần Hưng Đạo"),
    ("Khoan thư sức dân để làm kế sâu rễ bền gốc, đó là thượng sách giữ nước.", "Trần Hưng Đạo"),
    ("Học mà không suy nghĩ thì uổng công, suy nghĩ mà không học thì nguy hại.", "Khổng Tử"),
    ("Điều mình không muốn thì đừng làm cho người khác.", "Khổng Tử"),
    ("Ba người cùng đi, ắt có người là thầy ta.", "Khổng Tử"),
    ("Biết thì nói là biết, không biết thì nói là không biết, thế mới thật là biết.", "Khổng Tử"),
    ("Ôn cái cũ mà biết cái mới, có thể làm thầy được.", "Khổng Tử"),
    ("Không sợ đi chậm, chỉ sợ đứng yên.", "Ngạn ngữ Trung Hoa"),
    ("Hành trình ngàn dặm bắt đầu từ một bước chân.", "Lão Tử"),
    ("Biết người là trí, biết mình là sáng.", "Lão Tử"),
    ("Thắng người là có sức, thắng mình mới là mạnh.", "Lão Tử"),
    ("Biết đủ thì không nhục, biết dừng thì không nguy.", "Lão Tử"),
    ("Nước mềm yếu nhất đời, mà phá được cứng mạnh không gì hơn.", "Lão Tử"),
    ("Biết người biết ta, trăm trận không nguy.", "Tôn Tử"),
    ("Ngọc không mài không thành đồ quý, người không học không biết đạo.", "Lễ Ký"),
    ("Cây muốn lặng mà gió chẳng dừng, con muốn nuôi mà cha mẹ chẳng còn.", "Hàn Thi Ngoại Truyện"),
    ("Kế một năm không gì bằng trồng lúa, kế mười năm không gì bằng trồng cây, kế trăm năm không gì bằng trồng người.", "Quản Trọng"),
    ("Tôi chỉ biết một điều là tôi chẳng biết gì cả.", "Socrates"),
    ("Một cuộc đời không tự xét lại thì không đáng sống.", "Socrates"),
    ("Ta là những gì ta lặp đi lặp lại. Vậy sự xuất sắc không phải một hành động, mà là một thói quen.", "Theo Aristotle"),
    ("Gốc của học vấn thì đắng, nhưng quả của nó thì ngọt.", "Aristotle"),
    ("Không có cơn gió nào thuận cho người không biết mình đi về đâu.", "Seneca"),
    ("Ta khổ trong tưởng tượng nhiều hơn ngoài đời thật.", "Seneca"),
    ("Trong khi ta trì hoãn, cuộc đời trôi qua.", "Seneca"),
    ("Chẳng phải vì việc khó mà ta không dám làm; vì ta không dám làm nên việc mới khó.", "Seneca"),
    ("Đừng phí thời gian bàn một người tốt phải như thế nào. Hãy là người đó.", "Marcus Aurelius"),
    ("Cuộc đời ta là những gì ý nghĩ ta tạo nên.", "Marcus Aurelius"),
    ("Thứ cản đường lại trở thành con đường.", "Marcus Aurelius"),
    ("Không phải sự việc làm ta bận lòng, mà là cách ta nhìn sự việc.", "Epictetus"),
    ("Đừng mong mọi việc xảy ra như ý; hãy mong chúng xảy ra như chúng xảy ra, và ta sẽ bình an.", "Epictetus"),
    ("Thứ duy nhất không đổi là sự thay đổi.", "Heraclitus"),
    ("Không ai tắm hai lần trên cùng một dòng sông.", "Heraclitus"),
    ("Bắt đầu là một nửa công việc.", "Plato"),
    ("Hãy tử tế, vì ai bạn gặp cũng đang chiến đấu một trận chiến khó khăn.", "Ngạn ngữ"),
    ("Đầu tư vào tri thức đem lại lợi nhuận cao nhất.", "Benjamin Franklin"),
    ("Ngủ sớm, dậy sớm làm người khỏe mạnh, giàu có và khôn ngoan.", "Benjamin Franklin"),
    ("Không chuẩn bị tức là chuẩn bị cho thất bại.", "Benjamin Franklin"),
    ("Hãy nói cho tôi, tôi sẽ quên. Hãy dạy tôi, tôi sẽ nhớ. Hãy cho tôi tham gia, tôi sẽ học.", "Ngạn ngữ"),
    ("Cách tốt nhất để đoán trước tương lai là tạo ra nó.", "Abraham Lincoln"),
    ("Dù bạn là ai, hãy là một người tốt.", "Abraham Lincoln"),
    ("Thiên tài là một phần trăm cảm hứng và chín mươi chín phần trăm mồ hôi.", "Thomas Edison"),
    ("Tôi không thất bại. Tôi chỉ tìm ra mười nghìn cách không thành công.", "Thomas Edison"),
    ("Ai đọc sách sống ngàn cuộc đời trước khi chết. Người không đọc chỉ sống một.", "Ngạn ngữ"),
    ("Sách là ngọn đèn sáng bất diệt của trí tuệ con người.", "Ngạn ngữ"),
    ("Đọc sách mà không suy nghĩ chẳng khác gì ăn mà không tiêu.", "Edmund Burke"),
    ("Một cuốn sách hay là một người bạn tốt.", "Ngạn ngữ"),
    ("Hạnh phúc không phải là đích đến, mà là con đường ta đi.", "Ngạn ngữ"),
    ("Hãy sống như thể ngày mai bạn chết; hãy học như thể bạn sống mãi.", "Ngạn ngữ"),
    ("Người bi quan thấy khó khăn trong mỗi cơ hội; người lạc quan thấy cơ hội trong mỗi khó khăn.", "Ngạn ngữ"),
    ("Đừng đếm những ngày đã qua, hãy làm cho mỗi ngày đều đáng giá.", "Ngạn ngữ"),
    ("Ngày hôm nay là món quà, vì thế người ta gọi nó là hiện tại.", "Ngạn ngữ"),
    ("Mỗi sáng thức dậy, ta lại được sinh ra lần nữa. Điều ta làm hôm nay mới là quan trọng nhất.", "Theo lời Phật dạy"),
    ("Hận thù không bao giờ dập tắt được hận thù; chỉ có tình thương mới dập tắt được hận thù.", "Kinh Pháp Cú"),
    ("Tâm là chủ, tâm tạo tác tất cả.", "Kinh Pháp Cú"),
    ("Chiến thắng nghìn quân không bằng tự thắng mình.", "Kinh Pháp Cú"),
    ("Giọt nước nhỏ mãi cũng đầy bình.", "Kinh Pháp Cú"),
    ("Sức khỏe là vốn quý nhất.", "Tục ngữ"),
    ("Ăn chắc mặc bền.", "Tục ngữ"),
    ("Năng nhặt chặt bị.", "Tục ngữ"),
    ("Ăn cây nào rào cây ấy.", "Tục ngữ"),
    ("Thương người như thể thương thân.", "Tục ngữ"),
    ("Một miếng khi đói bằng một gói khi no.", "Tục ngữ"),
    ("Đất có lề, quê có thói.", "Tục ngữ"),
    ("Giấy rách phải giữ lấy lề.", "Tục ngữ"),
    ("Sông có khúc, người có lúc.", "Tục ngữ"),
    ("Trăm hay không bằng tay quen.", "Tục ngữ"),
    ("Mất lòng trước, được lòng sau.", "Tục ngữ"),
    ("Cẩn tắc vô áy náy.", "Tục ngữ"),
    ("Tiên học lễ, hậu học văn.", "Tục ngữ"),
    ("Chậm mà chắc.", "Tục ngữ"),
];

/// The built-in quotes.
pub fn built_in() -> Vec<Quote> {
    BUILT_IN.iter().map(|(text, author)| Quote { text: text.to_string(), author: author.to_string() }).collect()
}

/// `text — author` lines (`-` or `–` also separate them), `#` for comments.
pub fn parse(text: &str) -> Vec<Quote> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let split = [" — ", " – ", " - "].iter().find_map(|sep| line.rsplit_once(sep));
            match split {
                Some((text, author)) => Quote { text: text.trim().to_string(), author: author.trim().to_string() },
                None => Quote { text: line.to_string(), author: String::new() },
            }
        })
        .collect()
}

/// `quotes.txt` in `dir` if it has any quote, else the built-in ones.
pub fn load(dir: &Path) -> Vec<Quote> {
    let own = fs::read_to_string(dir.join("quotes.txt")).map(|t| parse(&t)).unwrap_or_default();
    if own.is_empty() { built_in() } else { own }
}

/// The quote of a day: the days walk the list with a step prime to its length, so that the
/// list goes round before a quote comes back, and two days in a row aren't neighbours.
pub fn of_day(quotes: &[Quote], date: NaiveDate) -> Option<&Quote> {
    if quotes.is_empty() {
        return None;
    }
    let n = quotes.len() as i64;
    let mut step = (n * 2 / 5).max(1);
    while gcd(step, n) != 1 {
        step += 1;
    }
    let day = date.num_days_from_ce() as i64;
    quotes.get((day * step).rem_euclid(n) as usize)
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_quote_once_a_round() {
        let quotes = built_in();
        let start = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let mut seen = std::collections::HashSet::new();
        for i in 0..quotes.len() as u64 {
            let q = of_day(&quotes, start + chrono::Days::new(i)).unwrap();
            assert!(seen.insert(q.text.clone()));
        }
        let a = of_day(&quotes, start).unwrap();
        let b = of_day(&quotes, start.succ_opt().unwrap()).unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn parses_own_quotes() {
        let q = parse("# mine\nBiết đủ là đủ — Lão Tử\n\nKhông tác giả\nA - B\n");
        assert_eq!(q.len(), 3);
        assert_eq!(q[0], Quote { text: "Biết đủ là đủ".into(), author: "Lão Tử".into() });
        assert_eq!(q[1].author, "");
        assert_eq!(q[2].author, "B");
    }
}
