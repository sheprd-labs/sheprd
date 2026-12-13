error-system-load-output = CPU와 메모리 출력을 이해하지 못했습니다.
error-system-load-remote = 이 호스트의 CPU와 메모리를 읽지 못했습니다.
# $system은 uname -s가 알려 주는 운영체제 이름입니다.
error-system-load-unsupported = { $system } 호스트에서는 CPU와 메모리를 읽을 수 없습니다.
error-system-load-bedside = 이 호스트의 bedside 데몬을 읽지 못했습니다.
# $version은 호스트의 bedside 데몬이 알려 주는 프로토콜 번호입니다.
error-system-load-bedside-protocol-older = 이 호스트의 bedside는 프로토콜 { $version }을(를) 사용하며, 이 Sheprd의 { $ours }보다 오래되었습니다. 그 호스트의 bedside를 업그레이드하세요.
error-system-load-bedside-protocol-newer = 이 호스트의 bedside는 프로토콜 { $version }을(를) 사용하며, 이 Sheprd의 { $ours }보다 새롭습니다. Sheprd를 업그레이드하세요.
error-system-load-bedside-protocol-unknown = 이 호스트의 bedside가 사용하는 프로토콜을 알려 주지 않습니다.
error-system-load-bedside-no-events = 이 호스트의 bedside는 이벤트를 보내지 않습니다.
error-system-load-bedside-unsupported = 이 호스트는 bedside로 읽지 않습니다.
