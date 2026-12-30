// Java Edition, configuration state (1.20.5+). The panel never forwards play packets.
use super::*;
use std::io::{ErrorKind, Result as Io};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
fn var(mut n: usize, b: &mut Vec<u8>) {
    while n >= 128 {
        b.push(n as u8 | 128);
        n >>= 7
    }
    b.push(n as u8)
}
fn string(s: &str, b: &mut Vec<u8>) {
    var(s.len(), b);
    b.extend(s.as_bytes())
}
fn number(b: &mut &[u8]) -> Option<usize> {
    let mut n = 0;
    for i in 0..5 {
        let (&x, rest) = b.split_first()?;
        *b = rest;
        n |= ((x & 127) as usize) << (7 * i);
        if x < 128 {
            return Some(n);
        }
    }
    None
}
async fn read(s: &mut TcpStream, max: usize) -> Io<Vec<u8>> {
    let mut header = vec![];
    for _ in 0..4 {
        header.push(s.read_u8().await?);
        if let Some(size) = number(&mut &header[..]) {
            if size > max || size == 0 {
                break;
            }
            let mut bytes = vec![0; size];
            s.read_exact(&mut bytes).await?;
            return Ok(bytes);
        }
    }
    Err(ErrorKind::InvalidData.into())
}
async fn send(s: &mut TcpStream, b: &[u8]) -> Io<()> {
    let mut packet = vec![];
    var(b.len(), &mut packet);
    packet.extend(b);
    s.write_all(&packet).await
}
async fn probe(host: &str, port: u16) -> Io<Vec<u8>> {
    let mut s = TcpStream::connect((host, port)).await?;
    let mut handshake = vec![0];
    var(767, &mut handshake);
    string(host, &mut handshake);
    handshake.extend(port.to_be_bytes());
    handshake.push(1);
    send(&mut s, &handshake).await?;
    send(&mut s, &[0]).await?;
    let info = read(&mut s, 1048576).await?;
    if info[0] != 0 {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(info)
}
async fn serve(mut s: TcpStream, host: String, port: u16, info: Arc<Vec<u8>>) -> Io<()> {
    let data = read(&mut s, 4096).await?;
    if data[0] != 0 {
        return Ok(());
    }
    let mut rest = &data[1..];
    let Some(protocol) = number(&mut rest) else {
        return Ok(());
    };
    match data.last() {
        Some(1) => {
            if read(&mut s, 8).await? != [0] {
                return Ok(());
            }
            send(&mut s, &info).await?;
            let ping = read(&mut s, 9).await?;
            if ping.len() == 9 && ping[0] == 1 {
                send(&mut s, &ping).await?
            }
        }
        Some(2) if protocol >= 766 => {
            let login = read(&mut s, 256).await?;
            if login[0] != 0 {
                return Ok(());
            }
            let mut name = &login[1..];
            let Some(len @ 1..=16) = number(&mut name) else {
                return Ok(());
            };
            if name.len() != len + 16 {
                return Ok(());
            }
            let mut success = vec![2];
            success.extend(&name[len..]);
            var(len, &mut success);
            success.extend(&name[..len]);
            success.push(0);
            if protocol <= 767 {
                success.push(0)
            }
            send(&mut s, &success).await?;
            if read(&mut s, 16).await? != [3] {
                return Ok(());
            }
            let mut transfer = vec![11];
            string(&host, &mut transfer);
            var(port as usize, &mut transfer);
            send(&mut s, &transfer).await?;
        }
        _ => {}
    }
    Ok(())
}
pub type Listeners = Mutex<HashMap<i64, tokio::task::JoinHandle<()>>>;
pub async fn close(a: &App, id: i64) {
    if let Some(task) = a.listeners.lock().await.remove(&id) {
        task.abort()
    }
}
async fn fetch_status(host: &str, port: u16) -> Option<Arc<Vec<u8>>> {
    tokio::time::timeout(Duration::from_secs(3), probe(host, port))
        .await
        .ok()?
        .ok()
        .map(Arc::new)
}
async fn listen(listener: TcpListener, host: String, port: u16, mut info: Arc<Vec<u8>>) {
    let limit = Arc::new(tokio::sync::Semaphore::new(64));
    loop {
        let until = tokio::time::sleep(Duration::from_secs(5));
        tokio::pin!(until);
        loop {
            tokio::select! {
            _=&mut until=>break,
            res=listener.accept()=>{
                let Ok((s,_))=res else{return};
                let Ok(permit)=limit.clone().try_acquire_owned()else{continue};
                let connection=serve(s,host.clone(),port,info.clone());
                tokio::spawn(async move{
                    let _guard=permit;
                    let _=tokio::time::timeout(Duration::from_secs(8),connection).await;
                });
            }
            }
        }
        let Some(next) = fetch_status(&host, port).await else {
            return;
        };
        info = next;
    }
}
pub async fn open(a: &App, id: i64, host: String) -> bool {
    let port = (25564 + id) as u16;
    let bind = env::var("TRANSFER_BIND").unwrap_or("0.0.0.0".into());
    if bind.is_empty() {
        return false;
    }
    if a.listeners
        .lock()
        .await
        .get(&id)
        .is_some_and(|t| !t.is_finished())
    {
        return true;
    }
    let Some(info) = fetch_status(&host, port).await else {
        return false;
    };
    let Ok(listener) = TcpListener::bind((bind, port)).await else {
        return false;
    };
    a.listeners
        .lock()
        .await
        .insert(id, tokio::spawn(listen(listener, host, port, info)));
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn java_login_then_direct_transfer() {
        for protocol in [767, 769] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mut client = TcpStream::connect(listener.local_addr().unwrap())
                .await
                .unwrap();
            let socket = listener.accept().await.unwrap().0;
            let task = tokio::spawn(serve(
                socket,
                "world.example".into(),
                25565,
                Arc::new(vec![]),
            ));
            let mut packet = vec![0];
            var(protocol, &mut packet);
            string("panel.example", &mut packet);
            packet.extend([99, 221, 2]);
            send(&mut client, &packet).await.unwrap();
            let mut login = vec![0];
            string("Player", &mut login);
            login.extend([1; 16]);
            send(&mut client, &login).await.unwrap();
            let success = read(&mut client, 64).await.unwrap();
            assert_eq!(success[0], 2);
            assert_eq!(success.len(), if protocol == 767 { 26 } else { 25 });
            send(&mut client, &[3]).await.unwrap();
            let packet = read(&mut client, 128).await.unwrap();
            assert_eq!(&packet[..15], b"\x0b\x0dworld.example");
            assert_eq!(number(&mut &packet[15..]), Some(25565));
            task.await.unwrap().unwrap();
        }
    }
}
